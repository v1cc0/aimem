//! AiMem graph — traverse rooms and wings in the memory store.

use std::collections::{HashMap, HashSet, VecDeque};

use thiserror::Error;

use crate::{
    db::{AimemDb, DbError},
    types::{RoomNode, Tunnel},
};

const DEFAULT_ROOM: &str = "general";

#[derive(Debug, Error)]
pub enum GraphError {
    #[error("db: {0}")]
    Db(#[from] DbError),
    #[error("turso: {0}")]
    Turso(#[from] turso::Error),
}

/// AiMem graph traversal.
#[derive(Debug, Clone)]
pub struct AimemGraph {
    db: AimemDb,
}

impl AimemGraph {
    pub fn new(db: AimemDb) -> Self {
        Self { db }
    }

    /// Build full room→wings mapping from the memory store.
    pub async fn build(&self) -> Result<(Vec<RoomNode>, Vec<Tunnel>), GraphError> {
        let conn = self.db.read_conn()?;
        let mut room_wings: HashMap<String, (HashSet<String>, i64)> = HashMap::new();

        let mut rows = conn
            .query(
                "SELECT room, wing, COUNT(*) as cnt \
                 FROM drawers \
                 GROUP BY room, wing",
                (),
            )
            .await?;

        while let Some(row) = rows.next().await? {
            let room = val_str(&row, 0);
            let wing = val_str(&row, 1);
            let cnt = row
                .get_value(2)
                .ok()
                .and_then(|v| v.as_integer().copied())
                .unwrap_or(0);
            if room.is_empty() || wing.is_empty() {
                continue;
            }
            let entry = room_wings.entry(room).or_insert((HashSet::new(), 0));
            entry.0.insert(wing);
            entry.1 += cnt;
        }

        let mut nodes: Vec<RoomNode> = room_wings
            .into_iter()
            .map(|(room, (wings, drawer_count))| {
                let mut wings: Vec<_> = wings.into_iter().collect();
                wings.sort();
                RoomNode {
                    room,
                    wings,
                    drawer_count,
                }
            })
            .collect();
        nodes.sort_by(|a, b| a.room.cmp(&b.room));

        let tunnels: Vec<Tunnel> = nodes
            .iter()
            .filter(|n| n.room != DEFAULT_ROOM && n.wings.len() >= 2)
            .map(|n| Tunnel {
                room: n.room.clone(),
                wings: n.wings.clone(),
                drawer_count: n.drawer_count,
            })
            .collect();

        Ok((nodes, tunnels))
    }

    /// BFS from a starting room, up to `max_hops`.
    pub async fn traverse(
        &self,
        start_room: &str,
        max_hops: usize,
    ) -> Result<Vec<TraversalNode>, GraphError> {
        let (nodes, _) = self.build().await?;
        let Some(start) = nodes.iter().find(|n| n.room == start_room) else {
            let suggestions: Vec<&str> = nodes
                .iter()
                .filter(|n| n.room.contains(start_room) || start_room.contains(n.room.as_str()))
                .take(5)
                .map(|n| n.room.as_str())
                .collect();
            return Ok(vec![TraversalNode {
                room: format!("Room '{start_room}' not found. Suggestions: {suggestions:?}"),
                wings: vec![],
                drawer_count: 0,
                hop: 0,
                connected_via: vec![],
            }]);
        };

        let mut visited: HashSet<&str> = HashSet::new();
        visited.insert(start_room);

        let mut results = vec![TraversalNode {
            room: start.room.clone(),
            wings: start.wings.clone(),
            drawer_count: start.drawer_count,
            hop: 0,
            connected_via: vec![],
        }];

        let mut frontier = VecDeque::from([(start, 0)]);

        while let Some((current, depth)) = frontier.pop_front() {
            // A shared default name does not connect otherwise unrelated wings.
            if depth >= max_hops || (current.room == DEFAULT_ROOM && current.wings.len() > 1) {
                continue;
            }
            let current_wings: HashSet<&str> = current.wings.iter().map(String::as_str).collect();

            // Visit rooms in name order so the first shortest path is deterministic.
            for node in &nodes {
                let room = node.room.as_str();
                if visited.contains(room) {
                    continue;
                }
                let shared: Vec<String> = node
                    .wings
                    .iter()
                    .filter(|w| current_wings.contains(w.as_str()))
                    .cloned()
                    .collect();
                if !shared.is_empty() {
                    visited.insert(room);
                    results.push(TraversalNode {
                        room: node.room.clone(),
                        wings: node.wings.clone(),
                        drawer_count: node.drawer_count,
                        hop: depth + 1,
                        connected_via: shared,
                    });
                    if depth + 1 < max_hops {
                        frontier.push_back((node, depth + 1));
                    }
                }
            }
        }

        results.sort_by(|a, b| {
            a.hop
                .cmp(&b.hop)
                .then(b.drawer_count.cmp(&a.drawer_count))
                .then(a.room.cmp(&b.room))
        });
        results.truncate(50);
        Ok(results)
    }

    /// Find rooms that bridge two wings.
    pub async fn find_tunnels(
        &self,
        wing_a: Option<&str>,
        wing_b: Option<&str>,
    ) -> Result<Vec<Tunnel>, GraphError> {
        let (_, mut tunnels) = self.build().await?;
        if let Some(wa) = wing_a {
            tunnels.retain(|t| t.wings.iter().any(|wing| wing == wa));
        }
        if let Some(wb) = wing_b {
            tunnels.retain(|t| t.wings.iter().any(|wing| wing == wb));
        }
        tunnels.sort_by(|a, b| b.drawer_count.cmp(&a.drawer_count));
        tunnels.truncate(50);
        Ok(tunnels)
    }

    /// Graph summary statistics.
    pub async fn stats(&self) -> Result<serde_json::Value, GraphError> {
        let (nodes, mut tunnels) = self.build().await?;
        tunnels.sort_by(|a, b| b.drawer_count.cmp(&a.drawer_count));
        let mut rooms_per_wing: HashMap<&str, usize> = HashMap::new();
        for node in &nodes {
            for wing in &node.wings {
                *rooms_per_wing.entry(wing).or_default() += 1;
            }
        }
        let mut rpw: Vec<_> = rooms_per_wing.into_iter().collect();
        rpw.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));

        Ok(serde_json::json!({
            "total_rooms": nodes.len(),
            "tunnel_rooms": tunnels.len(),
            "rooms_per_wing": rpw.into_iter().map(|(w, c)| serde_json::json!({"wing": w, "count": c})).collect::<Vec<_>>(),
            "top_tunnels": tunnels.iter().take(10).map(|t| serde_json::json!({
                "room": t.room, "wings": t.wings, "count": t.drawer_count,
            })).collect::<Vec<_>>(),
        }))
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TraversalNode {
    pub room: String,
    pub wings: Vec<String>,
    pub drawer_count: i64,
    pub hop: usize,
    pub connected_via: Vec<String>,
}

fn val_str(row: &turso::Row, idx: usize) -> String {
    match row.get_value(idx) {
        Ok(turso::Value::Text(s)) => s,
        Ok(turso::Value::Null) | Err(_) => String::new(),
        Ok(v) => format!("{v:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    async fn graph_with_drawers(drawers: &[(&str, &str)]) -> AimemGraph {
        let db = AimemDb::memory().await.unwrap();
        let conn = db.conn().unwrap();
        for (i, &(wing, room)) in drawers.iter().enumerate() {
            let id = i.to_string();
            conn.execute(
                "INSERT INTO drawers (id, wing, room, content) VALUES (?1, ?2, ?3, 'test')",
                [id.as_str(), wing, room],
            )
            .await
            .unwrap();
        }
        AimemGraph::new(db)
    }

    #[tokio::test]
    async fn multi_wing_general_is_visible_but_not_a_bridge() {
        let graph = graph_with_drawers(&[
            ("left", "general"),
            ("left", "general"),
            ("right", "general"),
            ("left", "origin"),
            ("right", "isolated"),
        ])
        .await;

        let (nodes, tunnels) = graph.build().await.unwrap();
        let general = nodes.iter().find(|node| node.room == "general").unwrap();
        assert_eq!(general.wings, ["left", "right"]);
        assert_eq!(general.drawer_count, 3);
        assert!(tunnels.is_empty());
        assert!(graph.find_tunnels(None, None).await.unwrap().is_empty());

        let stats = graph.stats().await.unwrap();
        assert_eq!(stats["total_rooms"], 3);
        assert_eq!(stats["tunnel_rooms"], 0);
        assert_eq!(
            stats["rooms_per_wing"],
            json!([{"wing": "left", "count": 2}, {"wing": "right", "count": 2}])
        );

        let reached = graph.traverse("origin", 3).await.unwrap();
        assert_eq!(reached.len(), 2);
        assert_eq!(reached[1].room, "general");
        assert_eq!(reached[1].hop, 1);
        assert_eq!(reached[1].connected_via, ["left"]);

        let reached = graph.traverse("general", 3).await.unwrap();
        assert_eq!(reached.len(), 1);
        assert_eq!(reached[0].room, "general");
        assert_eq!(reached[0].hop, 0);
    }

    #[tokio::test]
    async fn single_wing_general_can_reach_its_neighbors() {
        let graph = graph_with_drawers(&[
            ("left", "general"),
            ("left", "nearby"),
            ("right", "isolated"),
        ])
        .await;

        let reached = graph.traverse("general", 2).await.unwrap();
        assert_eq!(reached.len(), 2);
        assert_eq!(reached[1].room, "nearby");
        assert_eq!(reached[1].hop, 1);
        assert_eq!(reached[1].connected_via, ["left"]);
    }

    #[tokio::test]
    async fn traverse_and_tunnel_rankings_break_ties_by_room_name() {
        let graph = graph_with_drawers(&[
            ("left", "origin"),
            ("left", "zeta"),
            ("east", "zeta"),
            ("left", "alpha"),
            ("west", "alpha"),
            ("east", "goal"),
            ("west", "goal"),
            ("west", "goal"),
            ("left", "busy"),
            ("left", "busy"),
            ("left", "busy"),
        ])
        .await;

        let reached = graph.traverse("origin", 2).await.unwrap();
        let rooms: Vec<_> = reached.iter().map(|n| n.room.as_str()).collect();
        assert_eq!(rooms, ["origin", "busy", "alpha", "zeta", "goal"]);
        assert_eq!(reached[4].hop, 2);
        assert_eq!(reached[4].connected_via, ["west"]);

        let tunnels = graph.find_tunnels(None, None).await.unwrap();
        let rooms: Vec<_> = tunnels.iter().map(|t| t.room.as_str()).collect();
        assert_eq!(rooms, ["goal", "alpha", "zeta"]);
        let tunnels = graph
            .find_tunnels(Some("left"), Some("east"))
            .await
            .unwrap();
        let rooms: Vec<_> = tunnels.iter().map(|t| t.room.as_str()).collect();
        assert_eq!(rooms, ["zeta"]);
        let missing = graph.traverse("alph", 2).await.unwrap();
        assert_eq!(
            missing[0].room,
            "Room 'alph' not found. Suggestions: [\"alpha\"]"
        );
        assert_eq!(
            graph.stats().await.unwrap()["top_tunnels"],
            json!([
                {"room": "goal", "wings": ["east", "west"], "count": 3},
                {"room": "alpha", "wings": ["left", "west"], "count": 2},
                {"room": "zeta", "wings": ["east", "left"], "count": 2}
            ])
        );
    }
}
