use std::collections::BTreeMap;

use aimem_core::db::DbError;
use aimem_core::search::SearchError;
use aimem_core::{Drawer, HybridSearchResult, SearchResult, Searcher};
use anyhow::{Context, Result};
use chrono::Utc;
use serde_json::{Value, json};

use super::{Mode, ServerState, slugish};

const AIMEM_PROTOCOL: &str = "IMPORTANT — AiMem Memory Protocol:\n1. ON WAKE-UP: Call aimem_status to load the AiMem overview + AAAK spec.\n2. BEFORE RESPONDING about any person, project, or past event: call aimem_search FIRST. Never guess — verify.\n3. IF UNSURE about a fact: say 'let me check' and query AiMem. Wrong is worse than slow.\n4. STORAGE is not memory; storage + retrieval protocol is memory.";

const AAAK_SPEC: &str = "AAAK is AiMem's compressed memory dialect.\n- ENTITIES: short uppercase codes\n- EMOTIONS: *markers* inline\n- STRUCTURE: compact pipe-separated fields\n- DATES: ISO-8601\nRead it naturally; write it tightly.";

fn is_embedding_profile_mismatch(err: &DbError) -> bool {
    matches!(
        err,
        DbError::EmbeddingDimensionMismatch { .. } | DbError::EmbeddingModelMismatch { .. }
    )
}

impl ServerState {
    pub(super) async fn tool_status(&self) -> Result<Value> {
        let total_drawers = self.db.drawer_count().await?;
        let (wings, rooms) = self.db.taxonomy().await?;
        let embedding_profile = self.db.embedding_profile().await?;

        Ok(json!({
            "mode": match self.mode { Mode::Plain => "plain", Mode::Rag => "rag" },
            "total_drawers": total_drawers,
            "wings": counts_vec_to_map(wings),
            "rooms": counts_vec_to_map(rooms),
            "embedding_profile": {
                "provider": embedding_profile.provider,
                "model": embedding_profile.model,
                "dimension": embedding_profile.dimension,
            },
            "db_path": self.db_path.display().to_string(),
            "db_kind": if self.codes { Some("aimem-codes") } else { None },
            "protocol": AIMEM_PROTOCOL,
            "aaak_dialect": AAAK_SPEC,
        }))
    }

    pub(super) async fn tool_list_wings(&self) -> Result<Value> {
        let (wings, _) = self.db.taxonomy().await?;
        Ok(json!({ "wings": counts_vec_to_map(wings) }))
    }

    pub(super) async fn tool_list_rooms(&self, wing: Option<&str>) -> Result<Value> {
        Ok(json!({
            "wing": wing.unwrap_or("all"),
            "rooms": self.room_counts(wing).await?,
        }))
    }

    pub(super) async fn tool_get_taxonomy(&self) -> Result<Value> {
        Ok(json!({ "taxonomy": self.taxonomy_tree().await? }))
    }

    pub(super) async fn tool_get_aaak_spec(&self) -> Result<Value> {
        Ok(json!({ "aaak_spec": AAAK_SPEC }))
    }

    pub(super) async fn tool_search(
        &self,
        query: &str,
        limit: usize,
        wing: Option<&str>,
        room: Option<&str>,
    ) -> Result<Value> {
        let keyword_searcher = Searcher::keyword_only(self.db.clone());
        let keyword_results = keyword_searcher
            .keyword_fallback_search(query, wing, room, limit)
            .await?;

        let hybrid_results = match self.embedder().await {
            Ok(Some(embedder)) => {
                let searcher = Searcher::new(self.db.clone(), embedder);
                searcher.hybrid_search(query, wing, room, limit).await?
            }
            Ok(None) => Vec::new(),
            Err(err) if !keyword_results.is_empty() => {
                tracing::warn!("hybrid search unavailable, falling back to keyword search: {err}");
                Vec::new()
            }
            Err(err) => {
                return Ok(json!({
                    "query": query,
                    "limit": limit,
                    "wing": wing,
                    "room": room,
                    "strategy": "none",
                    "semantic_error": err.to_string(),
                    "results": [],
                }));
            }
        };
        Ok(search_payload(
            query,
            limit,
            wing,
            room,
            hybrid_results,
            keyword_results,
        ))
    }

    pub(super) async fn tool_check_duplicate(
        &self,
        content: &str,
        threshold: f32,
        limit: usize,
    ) -> Result<Value> {
        let exact_matches = self
            .db
            .find_drawers_by_exact_content(content, limit)
            .await?;

        if !exact_matches.is_empty() {
            return Ok(json!({
                "is_duplicate": true,
                "exact_matches": exact_matches.into_iter().map(drawer_to_json).collect::<Vec<_>>(),
                "semantic_matches": [],
                "threshold": threshold,
            }));
        }

        if self.codes {
            return Ok(
                json!({"is_duplicate": false, "exact_matches": [], "semantic_matches": [], "threshold": threshold}),
            );
        }

        let semantic_matches = match self.embedder().await {
            Ok(Some(embedder)) => {
                let searcher = Searcher::new(self.db.clone(), embedder);
                match searcher.find_duplicates(content, threshold, limit).await {
                    Ok(matches) => Ok(matches),
                    Err(err) => match &err {
                        SearchError::Embed(_) | SearchError::EmbedderUnavailable => Err(err.into()),
                        SearchError::Db(db_err) if is_embedding_profile_mismatch(db_err) => {
                            Err(err.into())
                        }
                        _ => return Err(err.into()),
                    },
                }
            }
            Ok(None) => Ok(Vec::new()),
            Err(err) => Err(err),
        }
        .unwrap_or_else(|err| {
            tracing::warn!("duplicate semantic check unavailable: {err}");
            Vec::new()
        });

        Ok(json!({
            "is_duplicate": !exact_matches.is_empty() || !semantic_matches.is_empty(),
            "exact_matches": exact_matches.into_iter().map(drawer_to_json).collect::<Vec<_>>(),
            "semantic_matches": semantic_matches.into_iter().map(search_result_to_json).collect::<Vec<_>>(),
            "threshold": threshold,
        }))
    }

    pub(super) async fn tool_add_drawer(
        &self,
        wing: &str,
        room: &str,
        content: &str,
        source_file: Option<&str>,
        added_by: Option<&str>,
    ) -> Result<Value> {
        let duplicate_report = if self.codes {
            let source = source_file.context("Codes writes require a Pi project source label")?;
            let (_, expected_wing) = crate::codes::portable_source(source)
                .context("Codes writes require a Pi portable source label")?;
            if wing != expected_wing || !crate::codes::is_portable_room(room) {
                anyhow::bail!("Codes writes require a matching portable Wing and Room");
            }
            let existing = self
                .db
                .find_drawers_by_exact_content_in_scope(content, source, room, 5)
                .await?;
            json!({
                "is_duplicate": !existing.is_empty(),
                "exact_matches": existing.into_iter().map(drawer_to_json).collect::<Vec<_>>(),
                "semantic_matches": [],
            })
        } else {
            self.tool_check_duplicate(content, 0.9, 5).await?
        };
        let is_duplicate = duplicate_report
            .get("is_duplicate")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        if is_duplicate {
            return Ok(json!({
                "added": false,
                "duplicate": true,
                "matches": duplicate_report,
            }));
        }

        let (embedding, mut embedding_error, embedding_profile) = if self.codes {
            (None, None, None)
        } else {
            match self.embedder().await {
                Ok(Some(embedder)) => {
                    let profile = Some((
                        embedder.provider_name().to_string(),
                        embedder.model_name().to_string(),
                    ));
                    match embedder.embed_one(content).await {
                        Ok(embedding) => (Some(embedding), None::<String>, profile),
                        Err(err) => (None, Some(err.to_string()), profile),
                    }
                }
                Ok(None) => (None, None, None),
                Err(err) => (None, Some(err.to_string()), None),
            }
        };

        let filed_at = Utc::now().to_rfc3339();
        let mut drawer = Drawer::new(
            drawer_id(wing, room, content, source_file, &filed_at),
            wing,
            room,
            content,
            added_by.unwrap_or("mcp"),
        )
        .with_filed_at(filed_at);
        if let Some(source_file) = source_file {
            drawer = drawer.with_source_file(source_file);
        }

        let (inserted, embedding_stored) = if let (Some(embedding), Some((provider, model))) =
            (embedding.as_deref(), embedding_profile.as_ref())
        {
            match self
                .db
                .insert_drawer_with_profile(&drawer, Some(embedding), provider, model)
                .await
            {
                Ok(inserted) => (inserted, inserted),
                Err(err) if is_embedding_profile_mismatch(&err) => {
                    tracing::warn!("drawer embedding incompatible, storing text only: {err}");
                    embedding_error = Some(err.to_string());
                    (self.db.insert_drawer(&drawer, None).await?, false)
                }
                Err(err) => return Err(err.into()),
            }
        } else {
            (self.db.insert_drawer(&drawer, None).await?, false)
        };

        Ok(json!({
            "added": inserted,
            "duplicate": false,
            "drawer": drawer_to_json(drawer),
            "embedding_stored": embedding_stored,
            "embedding_error": embedding_error,
        }))
    }

    pub(super) async fn tool_delete_drawer(&self, drawer_id: &str) -> Result<Value> {
        let deleted = self.db.delete_drawer(drawer_id).await?;
        Ok(json!({
            "deleted": deleted,
            "drawer_id": drawer_id,
        }))
    }

    async fn room_counts(&self, wing: Option<&str>) -> Result<BTreeMap<String, i64>> {
        let conn = self.db.conn()?;
        let mut rows = match wing {
            Some(wing) => {
                conn.query(
                    "SELECT room, COUNT(*) AS cnt FROM drawers WHERE wing = ?1 GROUP BY room ORDER BY cnt DESC, room ASC",
                    [wing],
                )
                .await?
            }
            None => {
                conn.query(
                    "SELECT room, COUNT(*) AS cnt FROM drawers GROUP BY room ORDER BY cnt DESC, room ASC",
                    (),
                )
                .await?
            }
        };

        let mut rooms = BTreeMap::new();
        while let Some(row) = rows.next().await? {
            if let Some((name, count)) = row_count_pair(&row)? {
                rooms.insert(name, count);
            }
        }
        Ok(rooms)
    }

    async fn taxonomy_tree(&self) -> Result<BTreeMap<String, BTreeMap<String, i64>>> {
        let conn = self.db.conn()?;
        let mut rows = conn
            .query(
                "SELECT wing, room, COUNT(*) AS cnt FROM drawers GROUP BY wing, room ORDER BY wing ASC, cnt DESC, room ASC",
                (),
            )
            .await?;

        let mut taxonomy = BTreeMap::new();
        while let Some(row) = rows.next().await? {
            let wing = value_to_string(row.get_value(0)?);
            let room = value_to_string(row.get_value(1)?);
            let count = row.get_value(2)?.as_integer().copied().unwrap_or(0);
            taxonomy
                .entry(wing)
                .or_insert_with(BTreeMap::new)
                .insert(room, count);
        }
        Ok(taxonomy)
    }
}

fn search_payload(
    query: &str,
    limit: usize,
    wing: Option<&str>,
    room: Option<&str>,
    hybrid_results: Vec<HybridSearchResult>,
    keyword_results: Vec<Drawer>,
) -> Value {
    let (strategy, results) = if !hybrid_results.is_empty() {
        (
            "hybrid",
            hybrid_results
                .into_iter()
                .map(hybrid_search_result_to_json)
                .collect::<Vec<_>>(),
        )
    } else if !keyword_results.is_empty() {
        (
            "keyword",
            keyword_results
                .into_iter()
                .map(drawer_to_json)
                .collect::<Vec<_>>(),
        )
    } else {
        ("none", Vec::new())
    };

    json!({
        "query": query,
        "limit": limit,
        "wing": wing,
        "room": room,
        "strategy": strategy,
        "results": results,
    })
}

pub(super) fn drawer_to_json(drawer: Drawer) -> Value {
    json!({
        "id": drawer.id,
        "wing": drawer.wing,
        "room": drawer.room,
        "content": drawer.content,
        "parts": drawer.parts,
        "source_file": drawer.source_file,
        "chunk_index": drawer.chunk_index,
        "added_by": drawer.added_by,
        "filed_at": drawer.filed_at,
    })
}

fn search_result_to_json(result: SearchResult) -> Value {
    json!({
        "id": result.drawer.id,
        "wing": result.drawer.wing,
        "room": result.drawer.room,
        "content": result.drawer.content,
        "parts": result.drawer.parts,
        "source_file": result.drawer.source_file,
        "similarity": result.similarity,
    })
}

fn hybrid_search_result_to_json(result: HybridSearchResult) -> Value {
    json!({
        "id": result.drawer.id,
        "wing": result.drawer.wing,
        "room": result.drawer.room,
        "content": result.drawer.content,
        "parts": result.drawer.parts,
        "source_file": result.drawer.source_file,
        "score": result.score,
        "semantic_similarity": result.semantic_similarity,
        "keyword_score": result.keyword_score,
    })
}

fn drawer_id(
    wing: &str,
    room: &str,
    content: &str,
    source_file: Option<&str>,
    filed_at: &str,
) -> String {
    let digest = md5::compute(
        format!(
            "{wing}\u{1f}{room}\u{1f}{}\u{1f}{content}\u{1f}{filed_at}",
            source_file.unwrap_or("")
        )
        .as_bytes(),
    );
    format!("drawer_{}_{}_{digest:x}", slugish(wing), slugish(room),)
}

fn counts_vec_to_map(items: Vec<(String, i64)>) -> BTreeMap<String, i64> {
    items.into_iter().collect()
}

fn row_count_pair(row: &turso::Row) -> Result<Option<(String, i64)>> {
    let name = value_to_string(row.get_value(0)?);
    let count = row.get_value(1)?.as_integer().copied().unwrap_or(0);
    if name.is_empty() {
        Ok(None)
    } else {
        Ok(Some((name, count)))
    }
}

fn value_to_string(value: turso::Value) -> String {
    match value {
        turso::Value::Text(text) => text,
        turso::Value::Null => String::new(),
        other => format!("{other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::drawer_id;

    #[test]
    fn drawer_id_preserves_slug_and_digest() {
        assert_eq!(
            drawer_id(
                "_A-é--B_",
                "中文",
                "keep full content",
                Some("README.md"),
                "2026-01-01T00:00:00Z",
            ),
            "drawer_a____b__ca501704125359fa4b3416943cd6b173"
        );
    }
}
