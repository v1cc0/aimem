//! Knowledge graph — temporal entity-relationship graph.
//!
//! Mirrors Python's knowledge_graph.py.  All stored in Turso (triples + entities tables).
//!
//! Usage:
//! ```rust,no_run
//! use aimem_core::{AimemDb, KnowledgeGraph};
//! # async fn run() -> anyhow::Result<()> {
//! let db = AimemDb::memory().await?;
//! let kg = KnowledgeGraph::new(db);
//! kg.add_triple("Max", "child_of", "Alice", Some("2015-04-01"), None).await?;
//! let facts = kg.query_entity("Max", None, "outgoing").await?;
//! # Ok(())
//! # }
//! ```

use chrono::Local;

use crate::{
    db::{AimemDb, DbError},
    types::{Entity, Triple},
};

#[derive(Debug, Clone)]
pub struct KnowledgeGraph {
    db: AimemDb,
}

impl KnowledgeGraph {
    pub fn new(db: AimemDb) -> Self {
        Self { db }
    }

    // ── Entities ─────────────────────────────────────────────────────────────

    /// Add or update an entity node.
    pub async fn add_entity(
        &self,
        name: &str,
        entity_type: &str,
        properties: Option<serde_json::Value>,
    ) -> Result<String, DbError> {
        let id = entity_id(name);
        let props = properties
            .map(|p| serde_json::to_string(&p).unwrap_or_else(|_| "{}".to_string()))
            .unwrap_or_else(|| "{}".to_string());
        let entity = Entity {
            id: id.clone(),
            name: name.to_string(),
            entity_type: entity_type.to_string(),
            properties: props,
            created_at: chrono::Utc::now().to_rfc3339(),
        };
        self.db.upsert_entity(&entity).await?;
        Ok(id)
    }

    // ── Triples ───────────────────────────────────────────────────────────────

    /// Add a triple (subject → predicate → object).
    ///
    /// Auto-creates entity nodes if they don't exist.
    /// Returns the existing ID if the normalized triple and both validity bounds match.
    pub async fn add_triple(
        &self,
        subject: &str,
        predicate: &str,
        object: &str,
        valid_from: Option<&str>,
        valid_to: Option<&str>,
    ) -> Result<String, DbError> {
        let sub_id = entity_id(subject);
        let obj_id = entity_id(object);
        let pred = normalize_predicate(predicate);

        self.db.ensure_entity(&sub_id, subject).await?;
        self.db.ensure_entity(&obj_id, object).await?;

        let conn = self.db.read_conn()?;
        let mut existing = conn
            .query(
                "SELECT id FROM triples \
                 WHERE subject = ?1 AND predicate = ?2 AND object = ?3 \
                 AND valid_from IS ?4 AND valid_to IS ?5 LIMIT 1",
                turso::params![
                    sub_id.as_str(),
                    pred.as_str(),
                    obj_id.as_str(),
                    valid_from,
                    valid_to
                ],
            )
            .await?;
        if let Some(row) = existing.next().await? {
            if let Ok(turso::Value::Text(id)) = row.get_value(0) {
                return Ok(id);
            }
        }

        let now = chrono::Utc::now().to_rfc3339();
        let triple_id = {
            let input = format!("{sub_id}{pred}{obj_id}{now}");
            let digest = md5::compute(input.as_bytes());
            format!("t_{sub_id}_{pred}_{obj_id}_{digest:x}")
        };

        let triple = Triple {
            id: triple_id.clone(),
            subject: sub_id,
            predicate: pred,
            object: obj_id,
            valid_from: valid_from.map(str::to_string),
            valid_to: valid_to.map(str::to_string),
            confidence: 1.0,
            source_closet: None,
            source_file: None,
            extracted_at: now,
            current: true,
        };
        self.db.insert_triple(&triple).await?;
        Ok(triple_id)
    }

    /// Mark a triple as no longer valid.
    pub async fn invalidate(
        &self,
        subject: &str,
        predicate: &str,
        object: &str,
        ended: Option<&str>,
    ) -> Result<u64, DbError> {
        let sub_id = entity_id(subject);
        let obj_id = entity_id(object);
        let pred = normalize_predicate(predicate);
        let ended = ended
            .map(str::to_string)
            .unwrap_or_else(|| Local::now().date_naive().to_string());
        self.db
            .invalidate_triple(&sub_id, &pred, &obj_id, &ended)
            .await
    }

    // ── Queries ───────────────────────────────────────────────────────────────

    /// Get all relationships for an entity.
    ///
    /// * `direction` — `"outgoing"` (entity→?), `"incoming"` (?→entity), `"both"`
    /// * `as_of`     — only facts valid at this date (YYYY-MM-DD), or all history if `None`
    pub async fn query_entity(
        &self,
        name: &str,
        as_of: Option<&str>,
        direction: &str,
    ) -> Result<Vec<Triple>, DbError> {
        let direction_filter = match direction {
            "outgoing" => "subject = ?1",
            "incoming" => "object = ?1",
            "both" => "subject = ?1 OR object = ?1",
            _ => return Ok(Vec::new()),
        };
        let eid = entity_id(name);
        let conn = self.db.read_conn()?;
        let sql = format!(
            "SELECT id, subject, predicate, object, valid_from, valid_to, \
             confidence, source_closet, source_file, extracted_at \
             FROM triples WHERE ({direction_filter}) \
             AND (?2 IS NULL OR ((valid_from IS NULL OR valid_from <= ?2) \
                            AND (valid_to IS NULL OR valid_to >= ?2)))"
        );
        let mut rows = conn
            .query(&sql, turso::params![eid.as_str(), as_of])
            .await?;
        let mut results = Vec::new();
        while let Some(row) = rows.next().await? {
            results.push(row_to_triple(&row)?);
        }
        Ok(results)
    }

    /// Chronological timeline of facts (optionally filtered by entity).
    pub async fn timeline(&self, entity: Option<&str>) -> Result<Vec<Triple>, DbError> {
        let conn = self.db.read_conn()?;
        let mut results = Vec::new();

        if let Some(name) = entity {
            let eid = entity_id(name);
            let mut rows = conn
                .query(
                    "SELECT id, subject, predicate, object, valid_from, valid_to, \
                     confidence, source_closet, source_file, extracted_at \
                     FROM triples \
                     WHERE subject = ?1 OR object = ?1 \
                     ORDER BY valid_from ASC LIMIT 100",
                    [eid.as_str()],
                )
                .await?;
            while let Some(row) = rows.next().await? {
                results.push(row_to_triple(&row)?);
            }
        } else {
            let mut rows = conn
                .query(
                    "SELECT id, subject, predicate, object, valid_from, valid_to, \
                     confidence, source_closet, source_file, extracted_at \
                     FROM triples \
                     ORDER BY valid_from ASC LIMIT 100",
                    (),
                )
                .await?;
            while let Some(row) = rows.next().await? {
                results.push(row_to_triple(&row)?);
            }
        }

        Ok(results)
    }

    /// Knowledge graph statistics.
    pub async fn stats(&self) -> Result<serde_json::Value, DbError> {
        let conn = self.db.read_conn()?;

        let entities = query_count(&conn, "SELECT COUNT(*) FROM entities").await?;
        let triples = query_count(&conn, "SELECT COUNT(*) FROM triples").await?;
        let current =
            query_count(&conn, "SELECT COUNT(*) FROM triples WHERE valid_to IS NULL").await?;

        let mut pred_rows = conn
            .query(
                "SELECT DISTINCT predicate FROM triples ORDER BY predicate",
                (),
            )
            .await?;
        let mut predicates = Vec::new();
        while let Some(row) = pred_rows.next().await? {
            if let Ok(turso::Value::Text(p)) = row.get_value(0) {
                predicates.push(p);
            }
        }

        Ok(serde_json::json!({
            "entities": entities,
            "triples": triples,
            "current_facts": current,
            "expired_facts": triples - current,
            "relationship_types": predicates,
        }))
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────────

fn entity_id(name: &str) -> String {
    name.to_lowercase().replace(' ', "_").replace('\'', "")
}

fn normalize_predicate(pred: &str) -> String {
    pred.to_lowercase().replace(' ', "_")
}

fn row_to_triple(row: &turso::Row) -> Result<Triple, DbError> {
    let valid_to_str = val_opt_str(row, 5);
    Ok(Triple {
        id: val_str(row, 0),
        subject: val_str(row, 1),
        predicate: val_str(row, 2),
        object: val_str(row, 3),
        valid_from: val_opt_str(row, 4),
        valid_to: valid_to_str.clone(),
        confidence: match row.get_value(6)? {
            turso::Value::Real(f) => f,
            turso::Value::Integer(i) => i as f64,
            _ => 1.0,
        },
        source_closet: val_opt_str(row, 7),
        source_file: val_opt_str(row, 8),
        extracted_at: val_str(row, 9),
        current: valid_to_str.is_none(),
    })
}

fn val_str(row: &turso::Row, idx: usize) -> String {
    match row.get_value(idx) {
        Ok(turso::Value::Text(s)) => s,
        Ok(turso::Value::Null) | Err(_) => String::new(),
        Ok(v) => format!("{v:?}"),
    }
}

fn val_opt_str(row: &turso::Row, idx: usize) -> Option<String> {
    match row.get_value(idx) {
        Ok(turso::Value::Text(s)) if !s.is_empty() => Some(s),
        _ => None,
    }
}

async fn query_count(conn: &turso::Connection, sql: &str) -> Result<i64, DbError> {
    let mut rows = conn.query(sql, ()).await?;
    let row = rows.next().await?;
    Ok(row
        .and_then(|r| r.get_value(0).ok())
        .and_then(|v| v.as_integer().copied())
        .unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn entity_fields(db: &AimemDb, id: &str) -> [String; 4] {
        let conn = db.read_conn().unwrap();
        let mut rows = conn
            .query(
                "SELECT name, type, properties, created_at FROM entities WHERE id = ?1",
                [id],
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().unwrap();
        std::array::from_fn(|i| row.get(i).unwrap())
    }

    #[tokio::test]
    async fn add_triple_creates_missing_entities_without_overwriting_existing_metadata() {
        let db = AimemDb::memory().await.unwrap();
        let kg = KnowledgeGraph::new(db.clone());
        let props = serde_json::json!({"role": "maintainer"});
        let alice = kg
            .add_entity("Alice's Team", "team", Some(props.clone()))
            .await
            .unwrap();
        let original = entity_fields(&db, &alice).await;
        assert_eq!(original[..3], ["Alice's Team", "team", &props.to_string()]);

        kg.add_triple("ALICES TEAM", "mentors", "Bob", None, None)
            .await
            .unwrap();
        assert_eq!(entity_fields(&db, &alice).await, original);
        let bob = entity_fields(&db, "bob").await;
        assert_eq!(bob[..3], ["Bob", "unknown", "{}"]);

        kg.add_triple("BOB", "reports to", "alices team", None, None)
            .await
            .unwrap();
        assert_eq!(entity_fields(&db, &alice).await, original);
        assert_eq!(entity_fields(&db, "bob").await, bob);

        assert_eq!(kg.add_entity("BOB", "person", None).await.unwrap(), "bob");
        assert_eq!(
            entity_fields(&db, "bob").await[..3],
            ["BOB", "person", "{}"]
        );
    }

    #[tokio::test]
    async fn add_triple_replays_only_matching_normalized_triples_and_bounds() {
        let kg = KnowledgeGraph::new(AimemDb::memory().await.unwrap());
        let jan = Some("2026-01-01");
        let feb = Some("2026-02-01");
        let mar = Some("2026-03-01");
        let apr = Some("2026-04-01");
        let windows = [
            (None, None),
            (jan, None),
            (feb, None),
            (jan, mar),
            (jan, apr),
            (None, mar),
        ];
        let mut history = Vec::new();
        for (from, to) in windows {
            let id = kg
                .add_triple("Alice Smith", "Works On", "AiMem", from, to)
                .await
                .unwrap();
            assert!(history.iter().all(|(earlier, _, _)| earlier != &id));
            history.push((id, from, to));
        }
        for (id, from, to) in &history {
            let replay = kg
                .add_triple("ALICE_SMITH", "works_on", "aimem", *from, *to)
                .await
                .unwrap();
            assert_eq!(&replay, id);
        }

        let facts = kg
            .query_entity("Alice Smith", None, "outgoing")
            .await
            .unwrap();
        assert_eq!(facts.len(), history.len());
        for (id, from, to) in history {
            let fact = facts.iter().find(|fact| fact.id == id).unwrap();
            assert_eq!(fact.valid_from.as_deref(), from);
            assert_eq!(fact.valid_to.as_deref(), to);
        }
    }

    #[tokio::test]
    async fn query_entity_filters_historical_directions_and_counts_self_triples_once() {
        let kg = KnowledgeGraph::new(AimemDb::memory().await.unwrap());
        for (subject, predicate, object, from, to) in [
            (
                "Alice",
                "self",
                "Alice",
                Some("2026-02-01"),
                Some("2026-02-01"),
            ),
            ("Alice", "out", "Bob", None, None),
            ("Bob", "in", "Alice", None, Some("2026-02-01")),
            ("Alice", "future", "Bob", Some("2026-02-02"), None),
            ("Bob", "expired", "Alice", None, Some("2026-01-31")),
            ("Bob", "other", "Bob", None, None),
        ] {
            kg.add_triple(subject, predicate, object, from, to)
                .await
                .unwrap();
        }
        for (date, direction, expected) in [
            (Some("2026-02-01"), "outgoing", &["out", "self"][..]),
            (Some("2026-02-01"), "incoming", &["in", "self"][..]),
            (Some("2026-02-01"), "both", &["in", "out", "self"][..]),
            (
                None,
                "both",
                &["expired", "future", "in", "out", "self"][..],
            ),
            (None, "unknown", &[][..]),
        ] {
            let facts = kg.query_entity("Alice", date, direction).await.unwrap();
            let mut predicates: Vec<_> = facts.iter().map(|fact| fact.predicate.as_str()).collect();
            predicates.sort_unstable();
            assert_eq!(
                predicates, expected,
                "date: {date:?}, direction: {direction}"
            );
        }
    }

    #[tokio::test]
    async fn query_entity_binds_as_of_as_a_literal_value() {
        let kg = KnowledgeGraph::new(AimemDb::memory().await.unwrap());
        let id = kg
            .add_triple("Alice", "knows", "Bob", None, None)
            .await
            .unwrap();
        let facts = kg
            .query_entity("Alice", Some("2026-02-01'"), "both")
            .await
            .unwrap();
        assert_eq!(facts.len(), 1);
        assert_eq!(facts[0].id, id);
    }
}
