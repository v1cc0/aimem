use crate::types::Drawer;

use super::{AimemDb, DbError, DbResult, val_to_string};

impl AimemDb {
    /// Insert a drawer.  Returns `false` if the ID already exists (no-op).
    pub async fn insert_drawer(
        &self,
        drawer: &Drawer,
        embedding: Option<&[f32]>,
    ) -> DbResult<bool> {
        if let Some(v) = embedding {
            if let Some((provider, model)) = Self::infer_profile_from_dimension(v.len()) {
                self.ensure_embedding_profile_for_write(v.len(), provider, model)
                    .await?;
            } else {
                self.ensure_embedding_dimension_for_write(v.len()).await?;
            }
        }

        self.insert_drawer_inner(drawer, embedding).await
    }

    /// Insert a drawer and validate the embedding profile against store metadata.
    pub async fn insert_drawer_with_profile(
        &self,
        drawer: &Drawer,
        embedding: Option<&[f32]>,
        provider: &str,
        model: &str,
    ) -> DbResult<bool> {
        if let Some(v) = embedding {
            self.ensure_embedding_profile_for_write(v.len(), provider, model)
                .await?;
        }

        self.insert_drawer_inner(drawer, embedding).await
    }

    async fn insert_drawer_inner(
        &self,
        drawer: &Drawer,
        embedding: Option<&[f32]>,
    ) -> DbResult<bool> {
        // Serialize embedding as JSON array for vector32()
        let emb_json: Option<String> = embedding.map(|v| {
            let nums: Vec<String> = v.iter().map(|f| f.to_string()).collect();
            format!("[{}]", nums.join(","))
        });
        let parts_json = serde_json::to_string(&drawer.parts)?;

        // Use vector32(?) to store embedding in Turso's native format
        let sql = if emb_json.is_some() {
            "INSERT OR IGNORE INTO drawers \
             (id, wing, room, content, parts, embedding, source_file, chunk_index, added_by, filed_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, vector32(?6), ?7, ?8, ?9, ?10)"
        } else {
            "INSERT OR IGNORE INTO drawers \
             (id, wing, room, content, parts, embedding, source_file, chunk_index, added_by, filed_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, ?8, ?9)"
        };

        self.with_write_retry("insert_drawer", move |conn| {
            let emb_json = emb_json.clone();
            let parts_json = parts_json.clone();
            async move {
                let rows_affected = if let Some(ref emb) = emb_json {
                    conn.execute(
                        sql,
                        turso::params![
                            drawer.id.as_str(),
                            drawer.wing.as_str(),
                            drawer.room.as_str(),
                            drawer.content.as_str(),
                            parts_json.as_str(),
                            emb.as_str(),
                            drawer.source_file.as_deref(),
                            drawer.chunk_index,
                            drawer.added_by.as_str(),
                            drawer.filed_at.as_str(),
                        ],
                    )
                    .await?
                } else {
                    conn.execute(
                        sql,
                        turso::params![
                            drawer.id.as_str(),
                            drawer.wing.as_str(),
                            drawer.room.as_str(),
                            drawer.content.as_str(),
                            parts_json.as_str(),
                            drawer.source_file.as_deref(),
                            drawer.chunk_index,
                            drawer.added_by.as_str(),
                            drawer.filed_at.as_str(),
                        ],
                    )
                    .await?
                };

                if rows_affected > 0 {
                    conn.execute(
                        "INSERT OR REPLACE INTO drawers_fts (drawer_id, search_text) VALUES (?1, ?2)",
                        turso::params![drawer.id.as_str(), drawer.content.as_str()],
                    )
                    .await?;
                }

                Ok(rows_affected > 0)
            }
        })
        .await
    }

    /// Check whether a drawer ID already exists.
    pub async fn drawer_exists(&self, id: &str) -> DbResult<bool> {
        let conn = self.read_conn()?;
        let mut rows = conn
            .query("SELECT 1 FROM drawers WHERE id = ?1 LIMIT 1", [id])
            .await?;
        Ok(rows.next().await?.is_some())
    }

    /// Check if a source file has already been mined.
    pub async fn source_already_mined(&self, source_file: &str) -> DbResult<bool> {
        let conn = self.read_conn()?;
        let mut rows = conn
            .query(
                "SELECT 1 FROM drawers WHERE source_file = ?1 LIMIT 1",
                [source_file],
            )
            .await?;
        Ok(rows.next().await?.is_some())
    }

    /// Delete a drawer by ID.
    pub async fn delete_drawer(&self, id: &str) -> DbResult<bool> {
        self.with_write_retry("delete_drawer", move |conn| async move {
            conn.execute("DELETE FROM drawers_fts WHERE drawer_id = ?1", [id])
                .await?;
            let n = conn
                .execute("DELETE FROM drawers WHERE id = ?1", [id])
                .await?;
            Ok(n > 0)
        })
        .await
    }

    /// Find drawers whose content exactly matches the provided text.
    pub async fn find_drawers_by_exact_content(
        &self,
        content: &str,
        limit: usize,
    ) -> DbResult<Vec<Drawer>> {
        let conn = self.read_conn()?;
        let mut rows = conn
            .query(
                "SELECT id, wing, room, content, parts, source_file, chunk_index, added_by, filed_at \
                 FROM drawers WHERE content = ?1 ORDER BY filed_at DESC LIMIT ?2",
                turso::params![content, limit as i64],
            )
            .await?;

        let mut drawers = Vec::new();
        while let Some(row) = rows.next().await? {
            drawers.push(row_to_drawer(&row)?);
        }
        Ok(drawers)
    }

    pub async fn find_drawers_by_exact_content_in_scope(
        &self,
        content: &str,
        source_file: &str,
        room: &str,
        limit: usize,
    ) -> DbResult<Vec<Drawer>> {
        let conn = self.read_conn()?;
        let mut rows = conn.query(
            "SELECT id, wing, room, content, parts, source_file, chunk_index, added_by, filed_at \
             FROM drawers WHERE content = ?1 AND source_file = ?2 AND room = ?3 ORDER BY filed_at DESC LIMIT ?4",
            turso::params![content, source_file, room, limit as i64],
        ).await?;
        let mut drawers = Vec::new();
        while let Some(row) = rows.next().await? {
            drawers.push(row_to_drawer(&row)?);
        }
        Ok(drawers)
    }

    /// Total drawer count.
    pub async fn drawer_count(&self) -> DbResult<i64> {
        let conn = self.read_conn()?;
        let mut rows = conn.query("SELECT COUNT(*) FROM drawers", ()).await?;
        let row = rows
            .next()
            .await?
            .ok_or_else(|| DbError::Conversion("COUNT returned no row".to_string()))?;
        Ok(row.get_value(0)?.as_integer().copied().unwrap_or(0))
    }

    /// Return wing → count and room → count aggregates.
    pub async fn taxonomy(&self) -> DbResult<(Vec<(String, i64)>, Vec<(String, i64)>)> {
        let conn = self.read_conn()?;

        let mut wing_rows = conn
            .query(
                "SELECT wing, COUNT(*) as cnt FROM drawers GROUP BY wing ORDER BY cnt DESC",
                (),
            )
            .await?;
        let mut wings: Vec<(String, i64)> = Vec::new();
        while let Some(row) = wing_rows.next().await? {
            let wing = match row.get_value(0)? {
                turso::Value::Text(s) => s,
                turso::Value::Null => String::new(),
                v => format!("{v:?}"),
            };
            let cnt = row.get_value(1)?.as_integer().copied().unwrap_or(0);
            wings.push((wing, cnt));
        }

        let mut room_rows = conn
            .query(
                "SELECT room, COUNT(*) as cnt FROM drawers GROUP BY room ORDER BY cnt DESC",
                (),
            )
            .await?;
        let mut rooms: Vec<(String, i64)> = Vec::new();
        while let Some(row) = room_rows.next().await? {
            let room = match row.get_value(0)? {
                turso::Value::Text(s) => s,
                turso::Value::Null => String::new(),
                v => format!("{v:?}"),
            };
            let cnt = row.get_value(1)?.as_integer().copied().unwrap_or(0);
            rooms.push((room, cnt));
        }

        Ok((wings, rooms))
    }

    /// Fetch all drawers in a wing (optionally filtered by room), ordered by filing time desc.
    pub async fn fetch_drawers(
        &self,
        wing: Option<&str>,
        room: Option<&str>,
        limit: usize,
    ) -> DbResult<Vec<Drawer>> {
        let conn = self.read_conn()?;
        let limit = (limit as i64).to_string();

        let (sql, params) = match (wing, room) {
            (Some(w), Some(r)) => (
                "SELECT id, wing, room, content, parts, source_file, chunk_index, added_by, filed_at \
                 FROM drawers WHERE wing = ?1 AND room = ?2 \
                 ORDER BY filed_at DESC LIMIT ?3",
                vec![w, r, limit.as_str()],
            ),
            (Some(w), None) => (
                "SELECT id, wing, room, content, parts, source_file, chunk_index, added_by, filed_at \
                 FROM drawers WHERE wing = ?1 \
                 ORDER BY filed_at DESC LIMIT ?2",
                vec![w, limit.as_str()],
            ),
            (None, Some(r)) => (
                "SELECT id, wing, room, content, parts, source_file, chunk_index, added_by, filed_at \
                 FROM drawers WHERE room = ?1 \
                 ORDER BY filed_at DESC LIMIT ?2",
                vec![r, limit.as_str()],
            ),
            (None, None) => (
                "SELECT id, wing, room, content, parts, source_file, chunk_index, added_by, filed_at \
                 FROM drawers ORDER BY filed_at DESC LIMIT ?1",
                vec![limit.as_str()],
            ),
        };

        let mut rows = conn.query(sql, params).await?;

        let mut drawers = Vec::new();
        while let Some(row) = rows.next().await? {
            drawers.push(row_to_drawer(&row)?);
        }
        Ok(drawers)
    }
}

fn row_to_drawer(row: &turso::Row) -> DbResult<Drawer> {
    Ok(Drawer {
        id: val_to_string(row, 0)?,
        wing: val_to_string(row, 1)?,
        room: val_to_string(row, 2)?,
        content: val_to_string(row, 3)?,
        parts: parse_parts(&val_to_string(row, 4)?)?,
        source_file: {
            let s = val_to_string(row, 5)?;
            if s.is_empty() { None } else { Some(s) }
        },
        chunk_index: row.get_value(6)?.as_integer().copied().unwrap_or(0),
        added_by: val_to_string(row, 7)?,
        filed_at: val_to_string(row, 8)?,
    })
}

fn parse_parts(raw: &str) -> Result<Vec<crate::types::ContentPart>, serde_json::Error> {
    if raw.is_empty() || raw == "[]" {
        Ok(Vec::new())
    } else {
        serde_json::from_str(raw)
    }
}
