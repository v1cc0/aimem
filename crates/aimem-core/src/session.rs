//! Portable, project-scoped session archives. These tables do not participate in recall.

use std::{fmt, marker::PhantomData};

use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::{Value, json};
use turso::{Connection, Row, params, transaction::TransactionBehavior};

pub const MAX_REQUEST_BYTES: usize = 8 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 32 * 1024;
const MAX_TITLE_BYTES: usize = 256;
const MAX_NOTE_BYTES: usize = 4 * 1024;
const MAX_BATCH: usize = 200;
const MAX_PAGE: i64 = 100;
const MAX_TIME: i64 = 9_007_199_254_740_991;

const SCHEMA: &str = "
CREATE TABLE aimem_session_state (
    project    TEXT PRIMARY KEY NOT NULL,
    enabled    INTEGER NOT NULL,
    last_since INTEGER NOT NULL
);
CREATE TABLE aimem_session_items (
    project TEXT NOT NULL,
    id      TEXT NOT NULL,
    session TEXT,
    time    INTEGER,
    role    TEXT,
    text    TEXT,
    title   TEXT,
    note    TEXT,
    PRIMARY KEY (project, id)
);
CREATE INDEX aimem_session_page ON aimem_session_items(project, time, id) WHERE text IS NOT NULL;
";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid_request")]
    InvalidRequest,
    #[error("sync_epoch_changed")]
    SyncEpochChanged,
    #[error("conflicting_item")]
    ConflictingItem,
    #[error("database_error")]
    Database(#[from] turso::Error),
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    time: i64,
    id: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    id: String,
    session: String,
    time: i64,
    role: String,
    text: String,
    title: Option<String>,
    note: Option<String>,
}

// Derived deserializers also accept positional arrays; the bridge only accepts objects.
struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct ObjectVisitor<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>> de::Visitor<'de> for ObjectVisitor<T> {
            type Value = Object<T>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an object")
            }

            fn visit_map<M: de::MapAccess<'de>>(
                self,
                map: M,
            ) -> std::result::Result<Self::Value, M::Error> {
                T::deserialize(de::value::MapAccessDeserializer::new(map)).map(Object)
            }
        }

        deserializer.deserialize_map(ObjectVisitor(PhantomData))
    }
}

// An explicit null must not turn an automatic put into an explicit import.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

// On edit both keys are mandatory, but null explicitly clears the value.
fn nullable<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    Option::deserialize(deserializer)
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Operation {
    Status {},
    Occupied {},
    Toggle {
        enabled: bool,
    },
    Put {
        items: Vec<Object<Item>>,
        #[serde(default, deserialize_with = "present")]
        since: Option<i64>,
    },
    List {
        #[serde(default, deserialize_with = "present")]
        after: Option<Object<Cursor>>,
        #[serde(default, deserialize_with = "present")]
        session: Option<String>,
        #[serde(default, deserialize_with = "present")]
        limit: Option<i64>,
    },
    Get {
        id: String,
    },
    Edit {
        id: String,
        #[serde(deserialize_with = "nullable")]
        title: Option<String>,
        #[serde(deserialize_with = "nullable")]
        note: Option<String>,
    },
    Delete {
        id: String,
    },
}

pub struct Request(Operation);

fn valid_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn valid_time(time: i64) -> bool {
    (1..=MAX_TIME).contains(&time)
}

fn valid_metadata(title: Option<&str>, note: Option<&str>) -> bool {
    title.is_none_or(|s| s.len() <= MAX_TITLE_BYTES)
        && note.is_none_or(|s| s.len() <= MAX_NOTE_BYTES)
}

impl Request {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_REQUEST_BYTES {
            return Err(Error::InvalidRequest);
        }
        let Object(op) = serde_json::from_slice(bytes).map_err(|_| Error::InvalidRequest)?;
        let valid = match &op {
            Operation::Status {} | Operation::Occupied {} | Operation::Toggle { .. } => true,
            Operation::Put { items, since } => {
                since.is_none_or(valid_time)
                    && items.len() <= MAX_BATCH
                    && items.iter().all(|Object(item)| {
                        valid_id(&item.id)
                            && valid_id(&item.session)
                            && valid_time(item.time)
                            && matches!(item.role.as_str(), "user" | "assistant")
                            && item.text.len() <= MAX_TEXT_BYTES
                            && valid_metadata(item.title.as_deref(), item.note.as_deref())
                    })
            }
            Operation::List {
                after,
                session,
                limit,
            } => {
                after
                    .as_ref()
                    .is_none_or(|Object(c)| valid_time(c.time) && valid_id(&c.id))
                    && session.as_deref().is_none_or(valid_id)
                    && limit.is_none_or(|n| (1..=MAX_PAGE).contains(&n))
            }
            Operation::Get { id } | Operation::Delete { id } => valid_id(id),
            Operation::Edit { id, title, note } => {
                valid_id(id) && valid_metadata(title.as_deref(), note.as_deref())
            }
        };
        valid.then_some(Self(op)).ok_or(Error::InvalidRequest)
    }

    pub fn writes(&self) -> bool {
        matches!(
            self.0,
            Operation::Toggle { .. }
                | Operation::Put { .. }
                | Operation::Edit { .. }
                | Operation::Delete { .. }
        )
    }

    /// Run one request on a connection to a verified Codes database.
    pub async fn execute(self, conn: &mut Connection, project: &str) -> Result<Value> {
        let writes = self.writes();
        let tx = conn
            .transaction_with_behavior(if writes {
                TransactionBehavior::Immediate
            } else {
                TransactionBehavior::Deferred
            })
            .await?;
        match execute(&tx, project, self.0, writes).await {
            Ok(value) => {
                tx.commit().await?;
                Ok(value)
            }
            Err(err) => {
                tx.rollback().await?;
                Err(err)
            }
        }
    }
}

async fn has_schema(conn: &Connection) -> turso::Result<bool> {
    let mut rows = conn
        .query(
            "SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'aimem_session_state'",
            (),
        )
        .await?;
    Ok(rows.next().await?.is_some())
}

async fn occupied_rows(conn: &Connection, project: Option<&str>) -> turso::Result<bool> {
    // project = COALESCE avoids matching tombstones or settings from other projects on split.
    let mut rows = conn
        .query(
            "SELECT 1 FROM aimem_session_state WHERE project = COALESCE(?1, project)
         UNION ALL SELECT 1 FROM aimem_session_items WHERE project = COALESCE(?1, project) LIMIT 1",
            [project],
        )
        .await?;
    Ok(rows.next().await?.is_some())
}

/// Whether a transfer would omit session items, tombstones or sync state.
pub async fn occupied(conn: &Connection, project: Option<&str>) -> turso::Result<bool> {
    Ok(has_schema(conn).await? && occupied_rows(conn, project).await?)
}

async fn state(conn: &Connection, project: &str) -> turso::Result<(bool, i64)> {
    let mut rows = conn
        .query(
            "SELECT enabled, last_since FROM aimem_session_state WHERE project = ?1",
            [project],
        )
        .await?;
    match rows.next().await? {
        Some(row) => Ok((row.get::<i64>(0)? != 0, row.get(1)?)),
        None => Ok((false, 0)),
    }
}

fn status(enabled: bool, last_since: i64) -> Value {
    json!({"enabled":enabled,"since":enabled.then_some(last_since)})
}

async fn execute(conn: &Connection, project: &str, op: Operation, writes: bool) -> Result<Value> {
    if !has_schema(conn).await? {
        if writes {
            conn.execute_batch(SCHEMA).await?;
        } else {
            return Ok(match op {
                Operation::Status {} => status(false, 0),
                Operation::Occupied {} => json!({"occupied":false}),
                Operation::List { .. } => json!({"items":[],"next":null}),
                _ => json!({"item":null}),
            });
        }
    }
    Ok(match op {
        Operation::Status {} => {
            let (enabled, since) = state(conn, project).await?;
            status(enabled, since)
        }
        Operation::Occupied {} => json!({"occupied":occupied_rows(conn, Some(project)).await?}),
        Operation::Toggle { enabled } => {
            let (previously_enabled, mut since) = state(conn, project).await?;
            if enabled != previously_enabled {
                if enabled {
                    // Keep epochs distinct even if the clock repeats or goes backwards.
                    since = chrono::Utc::now()
                        .timestamp_millis()
                        .max(since.saturating_add(1));
                    if !valid_time(since) {
                        return Err(turso::Error::ConversionFailure(
                            "session epoch out of range".into(),
                        )
                        .into());
                    }
                }
                conn.execute(
                    "INSERT INTO aimem_session_state (project, enabled, last_since) VALUES (?1, ?2, ?3)
                     ON CONFLICT(project) DO UPDATE SET enabled=excluded.enabled, last_since=excluded.last_since",
                    params![project, i64::from(enabled), since],
                ).await?;
            }
            status(enabled, since)
        }
        Operation::Put { items, since } => json!({"added":put(conn, project, items, since).await?}),
        Operation::List {
            after,
            session,
            limit,
        } => {
            list(
                conn,
                project,
                after.map(|Object(cursor)| cursor),
                session,
                limit.unwrap_or(MAX_PAGE),
            )
            .await?
        }
        Operation::Get { id } => {
            let mut rows = conn
                .query(
                    "SELECT id, session, time, role, text, title, note
                 FROM aimem_session_items WHERE project = ?1 AND id = ?2 AND text IS NOT NULL",
                    [project, &id],
                )
                .await?;
            let item = rows.next().await?.map(full_item).transpose()?;
            json!({"item":item})
        }
        Operation::Edit { id, title, note } => {
            let changed = conn.execute(
                "UPDATE aimem_session_items SET title = ?3, note = ?4
                 WHERE project = ?1 AND id = ?2 AND text IS NOT NULL AND (title IS NOT ?3 OR note IS NOT ?4)",
                params![project, id, title, note],
            ).await? != 0;
            json!({"changed":changed})
        }
        Operation::Delete { id } => {
            // Keep only project and ID, so replays cannot restore deleted content.
            let changed = conn.execute(
                "UPDATE aimem_session_items SET session = NULL, time = NULL, role = NULL, text = NULL, title = NULL, note = NULL
                 WHERE project = ?1 AND id = ?2 AND text IS NOT NULL",
                [project, &id],
            ).await? != 0;
            json!({"changed":changed})
        }
    })
}

fn full_item(row: Row) -> turso::Result<Item> {
    Ok(Item {
        id: row.get(0)?,
        session: row.get(1)?,
        time: row.get(2)?,
        role: row.get(3)?,
        text: row.get(4)?,
        title: row.get(5)?,
        note: row.get(6)?,
    })
}

async fn put(
    conn: &Connection,
    project: &str,
    items: Vec<Object<Item>>,
    since: Option<i64>,
) -> Result<usize> {
    if let Some(since) = since
        && state(conn, project).await? != (true, since)
    {
        return Err(Error::SyncEpochChanged);
    }
    let mut lookup = conn
        .prepare(
            "SELECT text IS NULL OR (session = ?3 AND time = ?4 AND role = ?5 AND text = ?6)
         FROM aimem_session_items WHERE project = ?1 AND id = ?2",
        )
        .await?;
    let mut insert = conn
        .prepare(
            "INSERT INTO aimem_session_items (project, id, session, time, role, text, title, note)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )
        .await?;
    let mut added = 0;
    for Object(item) in items {
        if since.is_some_and(|since| item.time <= since) {
            continue;
        }
        let existing = lookup
            .query(params![
                project,
                item.id.as_str(),
                item.session.as_str(),
                item.time,
                item.role.as_str(),
                item.text.as_str()
            ])
            .await?
            .next()
            .await?;
        if let Some(row) = existing {
            if row.get::<i64>(0)? == 0 {
                return Err(Error::ConflictingItem);
            }
        } else {
            insert
                .execute(params![
                    project,
                    item.id,
                    item.session,
                    item.time,
                    item.role,
                    item.text,
                    item.title,
                    item.note
                ])
                .await?;
            added += 1;
        }
    }
    Ok(added)
}

async fn list(
    conn: &Connection,
    project: &str,
    after: Option<Cursor>,
    session: Option<String>,
    limit: i64,
) -> turso::Result<Value> {
    let (time, id) = after.as_ref().map_or((0, ""), |c| (c.time, c.id.as_str()));
    let mut rows = conn.query(
        "SELECT id, session, time, role, title, note FROM aimem_session_items
         WHERE project = ?1 AND text IS NOT NULL AND (time, id) > (?2, ?3) AND (?4 IS NULL OR session = ?4)
         ORDER BY time, id LIMIT ?5",
        params![project, time, id, session, limit + 1],
    ).await?;
    let mut items = Vec::new();
    let mut cursor = None;
    while let Some(row) = rows.next().await? {
        if items.len() == limit as usize {
            return Ok(json!({"items":items,"next":cursor}));
        }
        let c = Cursor {
            id: row.get(0)?,
            time: row.get(2)?,
        };
        items.push(json!({"id": c.id, "session":row.get::<String>(1)?, "time":c.time, "role":row.get::<String>(3)?, "title":row.get::<Option<String>>(4)?, "note":row.get::<Option<String>>(5)?}));
        cursor = Some(c);
    }
    Ok(json!({"items":items,"next":null}))
}
