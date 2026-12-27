//! File miner — scan a project directory and file chunks into AiMem.
//!
//! Mirrors Python's miner.py.  Reads `aimem.yaml` from the project root
//! to discover the wing name and room definitions.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use walkdir::WalkDir;

use crate::{
    blocking_io,
    db::{AimemDb, DbError},
    embedder::{EmbedError, Embedder},
    types::{ContentPart, Drawer},
};

#[derive(Debug, Error)]
pub enum MinerError {
    #[error("db: {0}")]
    Db(#[from] DbError),
    #[error("embed: {0}")]
    Embed(#[from] EmbedError),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("yaml: {0}")]
    Yaml(#[from] serde_yaml::Error),
    #[error("config not found at {0}")]
    ConfigNotFound(String),
}

// ── Constants ────────────────────────────────────────────────────────────────

const CHUNK_SIZE: usize = 800; // chars per drawer
const CHUNK_OVERLAP: usize = 100; // overlap between adjacent chunks
pub const MIN_CHUNK: usize = 50; // skip tiny chunks

static READABLE_EXT: &[&str] = &[
    "txt",
    "md",
    "py",
    "js",
    "ts",
    "jsx",
    "tsx",
    "json",
    "yaml",
    "yml",
    "html",
    "css",
    "java",
    "go",
    "rs",
    "rb",
    "sh",
    "csv",
    "sql",
    "toml",
    "c",
    "cpp",
    "h",
    "hpp",
    "swift",
    "kt",
    "dart",
    "lua",
    "vim",
    "conf",
    "ini",
    "env",
    "Makefile",
    "Dockerfile",
];

static SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "__pycache__",
    ".venv",
    "venv",
    "env",
    "dist",
    "build",
    ".next",
    "coverage",
    ".aimem",
    "target",
    ".cargo",
    ".idea",
    ".vscode",
];

static SKIP_FILES: &[&str] = &[
    "aimem.yaml",
    "aimem.yml",
    ".gitignore",
    "package-lock.json",
    "Cargo.lock",
];

// ── Project config (aimem.yaml) ─────────────────────────────────────────

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RoomDef {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub keywords: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ProjectConfig {
    pub wing: String,
    #[serde(default = "default_rooms")]
    pub rooms: Vec<RoomDef>,
}

fn default_rooms() -> Vec<RoomDef> {
    vec![RoomDef {
        name: "general".to_string(),
        description: "All project files".to_string(),
        keywords: vec![],
    }]
}

impl ProjectConfig {
    pub fn load(project_dir: impl AsRef<Path>) -> Result<Self, MinerError> {
        let dir = project_dir.as_ref();
        let yaml = dir.join("aimem.yaml");
        let path = if yaml.exists() {
            yaml
        } else {
            return Err(MinerError::ConfigNotFound(dir.display().to_string()));
        };
        // ohmyrust:allow BLOCKING_IN_ASYNC_FILE reason="ProjectConfig::load is synchronous; async mining offloads it when running under Tokio."
        let raw = std::fs::read_to_string(&path)?;
        Ok(serde_yaml::from_str(&raw)?)
    }
}

// ── Mining stats ─────────────────────────────────────────────────────────────

#[derive(Debug, Default)]
pub struct MineStats {
    pub files_scanned: usize,
    pub files_skipped: usize, // already mined
    pub drawers_added: usize,
    pub rooms: HashMap<String, usize>,
}

// ── Miner ────────────────────────────────────────────────────────────────────

/// Project file miner.
#[derive(Clone)]
pub struct Miner {
    db: AimemDb,
    embedder: Option<Arc<dyn Embedder>>,
}

impl std::fmt::Debug for Miner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Miner")
            .field("db", &self.db)
            .field(
                "embedder",
                &self.embedder.as_ref().map(|_| "Some(Arc<dyn Embedder>)"),
            )
            .finish()
    }
}

impl Miner {
    /// Create a miner with optional embedding support.
    /// Pass `None` for `embedder` to store text only (no vector search).
    pub fn new(db: AimemDb, embedder: Option<Arc<dyn Embedder>>) -> Self {
        Self { db, embedder }
    }

    /// Mine a project directory into AiMem.
    ///
    /// # Arguments
    /// * `project_dir`   — path to the project root (must contain `aimem.yaml`)
    /// * `wing_override` — override the wing name from config
    /// * `agent`         — who is filing these drawers
    /// * `limit`         — max files to process (0 = all)
    /// * `dry_run`       — scan and report without writing
    // ohmyrust:allow RAW_BOOL_PARAM reason="Changing dry_run to an enum would break existing Miner::mine callers."
    pub async fn mine(
        &self,
        project_dir: impl AsRef<Path>,
        wing_override: Option<&str>,
        agent: &str,
        limit: usize,
        dry_run: bool,
    ) -> Result<MineStats, MinerError> {
        let project_dir = project_dir.as_ref().to_path_buf();
        let (project_dir, cfg, files) = blocking_io::run_blocking(move || {
            let project_dir = project_dir.canonicalize()?;
            let cfg = ProjectConfig::load(&project_dir)?;
            let files = scan_files(&project_dir);
            Ok::<_, MinerError>((project_dir, cfg, files))
        })
        .await??;
        let wing = wing_override.unwrap_or(&cfg.wing);
        let files: Vec<_> = if limit > 0 {
            files.into_iter().take(limit).collect()
        } else {
            files
        };

        let mut stats = MineStats {
            files_scanned: files.len(),
            ..Default::default()
        };

        for filepath in &files {
            let source = filepath.to_string_lossy().to_string();

            // Skip already-mined files
            if !dry_run && self.db.source_already_mined(&source).await? {
                stats.files_skipped += 1;
                continue;
            }

            let content = match blocking_io::read_to_string(filepath).await {
                Ok(c) => c,
                Err(_) => continue,
            };
            let content = content.trim();
            if content.len() < MIN_CHUNK {
                continue;
            }

            let room = detect_room(filepath, content, &cfg.rooms, &project_dir);
            let chunks = chunk_text(content);

            if dry_run {
                tracing::info!(
                    "[DRY RUN] {} → room:{} ({} chunks)",
                    filepath.file_name().unwrap_or_default().to_string_lossy(),
                    room,
                    chunks.len()
                );
                stats.drawers_added += chunks.len();
                *stats.rooms.entry(room).or_default() += 1;
                continue;
            }

            let embeddings = embed_chunks(self.embedder.as_deref(), &chunks, &source).await;
            let now = chrono::Utc::now().to_rfc3339();
            let mut file_drawers = 0usize;
            for (i, chunk) in chunks.into_iter().enumerate() {
                let id = drawer_id(wing, &room, &source, i);
                let drawer = Drawer::new(id, wing, room.clone(), chunk, agent)
                    .with_source_file(source.clone())
                    .with_chunk_index(i as i64)
                    .with_filed_at(now.clone());
                let inserted = if let (Some(vectors), Some(embedder)) =
                    (embeddings.as_ref(), self.embedder.as_ref())
                {
                    self.db
                        .insert_drawer_with_profile(
                            &drawer,
                            Some(&vectors[i]),
                            embedder.provider_name(),
                            embedder.model_name(),
                        )
                        .await?
                } else {
                    self.db.insert_drawer(&drawer, None).await?
                };
                if inserted {
                    file_drawers += 1;
                }
            }

            if file_drawers > 0 {
                stats.drawers_added += file_drawers;
                *stats.rooms.entry(room).or_default() += 1;
                tracing::debug!(
                    "✓ {} +{}",
                    filepath.file_name().unwrap_or_default().to_string_lossy(),
                    file_drawers
                );
            }
        }

        Ok(stats)
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────────

pub(crate) async fn embed_chunks(
    embedder: Option<&dyn Embedder>,
    chunks: &[String],
    source: &str,
) -> Option<Vec<Vec<f32>>> {
    let embedder = embedder?;
    if chunks.is_empty() {
        return None;
    }
    let inputs: Vec<_> = chunks
        .iter()
        .map(|text| vec![ContentPart::text(text)])
        .collect();
    match embedder.embed(&inputs).await {
        Ok(vectors) if vectors.len() == chunks.len() => Some(vectors),
        Ok(vectors) => {
            tracing::warn!(
                source,
                expected = chunks.len(),
                actual = vectors.len(),
                "embedding batch size mismatch; storing text only"
            );
            None
        }
        Err(err) => {
            tracing::warn!("embedding failed for {source}: {err}; storing text only");
            None
        }
    }
}

/// Scan a project directory for all readable files.
pub fn scan_files(project_dir: &Path) -> Vec<PathBuf> {
    WalkDir::new(project_dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            !SKIP_DIRS.contains(&name.as_ref())
        })
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter(|e| {
            let name = e.file_name().to_string_lossy();
            if SKIP_FILES.contains(&name.as_ref()) {
                return false;
            }
            let ext = e
                .path()
                .extension()
                .map(|x| x.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            // Accept files with known extensions OR no extension (Makefile, Dockerfile…)
            READABLE_EXT.contains(&ext.as_str()) || ext.is_empty()
        })
        .map(|e| e.into_path())
        .collect()
}

/// Route a file to the best-matching room.
///
/// Priority:
/// 1. Directory path component matches a room name
/// 2. Filename stem matches a room name
/// 3. Content keyword scoring
/// 4. Fallback: "general"
pub fn detect_room(
    filepath: &Path,
    content: &str,
    rooms: &[RoomDef],
    project_root: &Path,
) -> String {
    let relative = filepath
        .strip_prefix(project_root)
        .unwrap_or(filepath)
        .to_string_lossy()
        .to_lowercase();
    let stem = filepath
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let path_parts: Vec<&str> = relative.split('/').collect();

    // Priority 1: directory component
    for part in path_parts.iter().take(path_parts.len().saturating_sub(1)) {
        for room in rooms {
            let rn = room.name.to_lowercase();
            if rn == *part || part.contains(rn.as_str()) {
                return room.name.clone();
            }
        }
    }

    // Priority 2: filename stem
    for room in rooms {
        let rn = room.name.to_lowercase();
        if stem.contains(rn.as_str()) || rn.contains(stem.as_str()) {
            return room.name.clone();
        }
    }

    // Priority 3: keyword scoring
    let content_lower = content[..content.floor_char_boundary(2000)].to_lowercase();
    let mut scores: Vec<(usize, &str)> = rooms
        .iter()
        .map(|r| {
            let score = r
                .keywords
                .iter()
                .chain(std::iter::once(&r.name))
                .filter(|kw| !kw.is_empty())
                .map(|kw| content_lower.matches(kw.to_lowercase().as_str()).count())
                .sum();
            (score, r.name.as_str())
        })
        .collect();
    scores.sort_by_key(|a| std::cmp::Reverse(a.0));
    if let Some((score, name)) = scores.first()
        && *score > 0
    {
        return name.to_string();
    }

    "general".to_string()
}

/// Split content into overlapping chunks, preferring paragraph boundaries.
pub fn chunk_text(content: &str) -> Vec<String> {
    let content = content.trim();
    if content.is_empty() {
        return vec![];
    }

    let mut chunks = Vec::new();
    let mut start = 0usize;

    while start < content.len() {
        let end = content.floor_char_boundary(start + CHUNK_SIZE);

        // Try to break at paragraph boundary
        let end = if end < content.len() {
            let slice = &content[start..end];
            if let Some(pos) = slice.rfind("\n\n") {
                if pos > CHUNK_SIZE / 2 {
                    start + pos
                } else if let Some(pos2) = slice.rfind('\n') {
                    if pos2 > CHUNK_SIZE / 2 {
                        start + pos2
                    } else {
                        end
                    }
                } else {
                    end
                }
            } else if let Some(pos) = slice.rfind('\n') {
                if pos > CHUNK_SIZE / 2 {
                    start + pos
                } else {
                    end
                }
            } else {
                end
            }
        } else {
            end
        };

        let chunk = content[start..end].trim().to_string();
        if chunk.len() >= MIN_CHUNK {
            chunks.push(chunk);
        }

        // Advance with overlap
        start = if end < content.len() {
            content.floor_char_boundary(end.saturating_sub(CHUNK_OVERLAP))
        } else {
            end
        };
    }

    chunks
}

/// Deterministic drawer ID from wing/room/source/chunk_index.
fn drawer_id(wing: &str, room: &str, source_file: &str, chunk_index: usize) -> String {
    let input = format!("{wing}{room}{source_file}{chunk_index}");
    let digest = md5::compute(input.as_bytes());
    format!("drawer_{wing}_{room}_{digest:x}")
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mine_preserves_config_errors_and_dry_run() -> anyhow::Result<()> {
        let project = tempfile::tempdir()?;
        let project_path = tokio::fs::canonicalize(project.path()).await?;
        let db = AimemDb::memory().await?;
        let miner = Miner::new(db.clone(), None);
        assert!(matches!(
            miner.mine(project.path(), None, "test", 1, true).await,
            Err(MinerError::ConfigNotFound(path)) if path == project_path.display().to_string()
        ));

        tokio::fs::write(project.path().join("aimem.yaml"), "wing: project\n").await?;
        let content = "Important project notes that are long enough to make a drawer.";
        tokio::fs::write(project.path().join("notes.md"), content).await?;

        let preview = miner.mine(project.path(), None, "test", 1, true).await?;
        assert_eq!(preview.files_scanned, 1);
        assert_eq!(preview.drawers_added, 1);
        assert_eq!(preview.rooms.get("general"), Some(&1));
        assert_eq!(db.drawer_count().await?, 0);

        let filed = miner.mine(project.path(), None, "test", 1, false).await?;
        assert_eq!(filed.drawers_added, 1);
        let drawers = db
            .fetch_drawers(Some("project"), Some("general"), 10)
            .await?;
        assert_eq!(drawers.len(), 1);
        assert_eq!(drawers[0].content, content);
        Ok(())
    }

    #[test]
    fn test_chunk_text_basic() {
        let text = "hello world".repeat(200);
        let chunks = chunk_text(&text);
        assert!(!chunks.is_empty());
        for c in &chunks {
            assert!(c.len() <= CHUNK_SIZE + CHUNK_OVERLAP);
        }
    }

    #[test]
    fn chunk_text_handles_unicode_boundaries() {
        for (marker, offset, first_end, next_start) in [
            (
                "日本語",
                CHUNK_SIZE - 1,
                CHUNK_SIZE - 1,
                CHUNK_SIZE - 1 - CHUNK_OVERLAP,
            ),
            (
                "🙂",
                CHUNK_SIZE - CHUNK_OVERLAP - 1,
                CHUNK_SIZE,
                CHUNK_SIZE - CHUNK_OVERLAP - 1,
            ),
        ] {
            let text = format!(
                "{}{marker}{}tail",
                "a".repeat(offset),
                "b".repeat(CHUNK_SIZE)
            );
            let chunks = chunk_text(&text);
            assert_eq!(chunks[0], text[..first_end]);
            assert!(chunks[1].starts_with(&text[next_start..first_end]));
            assert!(chunks[1].contains(marker));
            assert!(chunks.last().unwrap().ends_with("tail"));
            assert!(chunks.iter().all(|chunk| chunk.len() <= CHUNK_SIZE));
        }
    }

    #[test]
    fn detect_room_handles_unicode_boundaries() {
        let prefix = format!("database {}", "x".repeat(1999 - "database ".len()));
        let rooms = [RoomDef {
            name: "backend".into(),
            description: String::new(),
            keywords: vec![String::new(), "database".into()],
        }];
        assert_eq!(
            detect_room(
                Path::new("/proj/main.rs"),
                &format!("{prefix}中文"),
                &rooms,
                Path::new("/proj")
            ),
            "backend"
        );
    }

    #[test]
    fn test_detect_room_fallback() {
        let rooms = vec![RoomDef {
            name: "general".to_string(),
            description: "all".to_string(),
            keywords: vec![],
        }];
        let path = PathBuf::from("/proj/src/main.rs");
        let room = detect_room(&path, "fn main() {}", &rooms, Path::new("/proj"));
        assert_eq!(room, "general");
    }

    #[test]
    fn test_detect_room_by_keyword() {
        let rooms = vec![
            RoomDef {
                name: "backend".to_string(),
                description: "".to_string(),
                keywords: vec!["database".to_string(), "query".to_string()],
            },
            RoomDef {
                name: "general".to_string(),
                description: "".to_string(),
                keywords: vec![],
            },
        ];
        let path = PathBuf::from("/proj/main.rs");
        let room = detect_room(
            &path,
            "SELECT * FROM users; database query optimization",
            &rooms,
            Path::new("/proj"),
        );
        assert_eq!(room, "backend");
    }
}
