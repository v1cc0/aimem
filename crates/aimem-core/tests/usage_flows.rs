use std::{fs, sync::Arc};

use aimem_core::{
    AimemDb, Config, ContentPart, Embedder, KnowledgeGraph, MemoryStack, Miner, Searcher,
    convo::ConvoMiner,
    embedder::EmbedError,
    layers::{l0_render, l1_generate},
};
use anyhow::Result;
use async_trait::async_trait;
use tempfile::tempdir;

struct BatchEmbedder(isize);

#[async_trait]
impl Embedder for BatchEmbedder {
    async fn embed(&self, inputs: &[Vec<ContentPart>]) -> Result<Vec<Vec<f32>>, EmbedError> {
        Ok(vec![
            vec![1.0, 0.0];
            inputs.len().saturating_add_signed(self.0)
        ])
    }

    fn dimension(&self) -> usize {
        2
    }

    fn provider_name(&self) -> &str {
        "test"
    }

    fn model_name(&self) -> &str {
        "batch"
    }
}

const END_MARKER: &str = "retainedendmarker";

async fn assert_mined_batch(
    db: AimemDb,
    wing: &str,
    room: &str,
    count_offset: isize,
) -> Result<()> {
    let mut drawers = db.fetch_drawers(Some(wing), Some(room), 10).await?;
    drawers.sort_by_key(|drawer| drawer.chunk_index);
    assert_eq!(drawers.len(), 3, "vector count offset: {count_offset}");
    assert!(drawers[2].content.ends_with(END_MARKER));
    assert_eq!(
        db.embedding_dimension().await?,
        (count_offset == 0).then_some(2)
    );
    let hits = Searcher::keyword_only(db)
        .keyword_search(END_MARKER, Some(wing), Some(room), 5)
        .await?;
    assert!(hits.iter().any(|drawer| drawer.id == drawers[2].id));
    Ok(())
}

#[test]
fn plain_file_operations_work_without_tokio() -> Result<()> {
    let temp = tempdir()?;
    let project_dir = temp.path().join("project");
    let convo_dir = temp.path().join("exports");
    let cfg = Config {
        db_path: temp.path().join("palace/nested/aimem.db"),
        identity_path: temp.path().join("identity.txt"),
        ..Config::default()
    };
    fs::create_dir(&project_dir)?;
    fs::create_dir(&convo_dir)?;
    fs::write(project_dir.join("aimem.yaml"), "wing: project\n")?;
    fs::write(
        project_dir.join("notes.md"),
        "Important project notes that are long enough to make a drawer.",
    )?;
    fs::write(
        convo_dir.join("session.txt"),
        "A valid conversation transcript with enough text for a drawer.",
    )?;
    fs::write(&cfg.identity_path, "identity")?;
    assert!(!temp.path().join("palace").exists());

    futures_executor::block_on(async {
        assert!(tokio::runtime::Handle::try_current().is_err());
        let db = AimemDb::open(&cfg.db_path).await?;
        let project = Miner::new(db.clone(), None)
            .mine(&project_dir, None, "test", 0, false)
            .await?;
        let convo = ConvoMiner::new(db.clone(), None)
            .mine(&convo_dir, "chat", "archive", "test", 0, false)
            .await?;
        assert_eq!(project.drawers_added, 1);
        assert_eq!(convo.drawers_added, 1);
        assert_eq!(db.embedding_dimension().await?, None);

        assert!(
            l0_render(&temp.path().join("missing.txt"))
                .await
                .contains("No identity configured")
        );
        assert_eq!(l0_render(&cfg.identity_path).await, "identity");
        let status = MemoryStack::new(db, Arc::new(BatchEmbedder(0)), &cfg)
            .status()
            .await?;
        assert_eq!(status["total_drawers"], 2);
        assert_eq!(status["identity_exists"], true);
        assert_eq!(status["identity_tokens_est"], 2);
        assert!(cfg.db_path.is_file());
        Ok(())
    })
}

#[tokio::test]
async fn project_miner_preserves_text_with_wrong_embedding_batch_size() -> Result<()> {
    let temp = tempdir()?;
    fs::write(temp.path().join("aimem.yaml"), "wing: project\n")?;
    fs::write(
        temp.path().join("notes.md"),
        format!("{}{END_MARKER}", "local notes ".repeat(145)),
    )?;

    for count_offset in [-1, 1, 0] {
        let db = AimemDb::memory().await?;
        let miner = Miner::new(db.clone(), Some(Arc::new(BatchEmbedder(count_offset))));
        let stats = miner.mine(temp.path(), None, "test", 0, false).await?;
        assert_eq!(
            stats.drawers_added, 3,
            "vector count offset: {count_offset}"
        );
        assert_mined_batch(db, "project", "general", count_offset).await?;
    }
    Ok(())
}

#[tokio::test]
async fn convo_miner_preserves_text_with_wrong_embedding_batch_size() -> Result<()> {
    let temp = tempdir()?;
    fs::write(
        temp.path().join("session.txt"),
        format!("{}{END_MARKER}", "local transcript ".repeat(100)),
    )?;

    for count_offset in [-1, 1, 0] {
        let db = AimemDb::memory().await?;
        let miner = ConvoMiner::new(db.clone(), Some(Arc::new(BatchEmbedder(count_offset))));
        let stats = miner
            .mine(temp.path(), "chat", "archive", "test", 0, false)
            .await?;
        assert_eq!(
            stats.drawers_added, 3,
            "vector count offset: {count_offset}"
        );
        assert_mined_batch(db, "chat", "archive", count_offset).await?;
    }
    Ok(())
}

#[tokio::test]
async fn project_mining_and_keyword_search_flow_works() -> Result<()> {
    let temp = tempdir()?;
    let project_dir = temp.path().join("demo-app");
    fs::create_dir_all(project_dir.join("src"))?;

    fs::write(
        project_dir.join("aimem.yaml"),
        r#"
wing: demo_app
rooms:
  - name: backend
    description: backend code
    keywords: [router, database, rust]
  - name: decisions
    description: decisions
    keywords: [decided, tradeoff]
"#,
    )?;

    fs::write(
        project_dir.join("src/lib.rs"),
        "We decided to keep the backend in Rust and Turso because the router and database logic must stay local and predictable.",
    )?;

    let db_path = temp.path().join("aimem.db");
    let db = AimemDb::open(&db_path).await?;
    let miner = Miner::new(db.clone(), None);

    let stats = miner
        .mine(&project_dir, None, "usage-test", 0, false)
        .await?;

    assert_eq!(stats.files_scanned, 1);
    assert_eq!(stats.files_skipped, 0);
    assert!(stats.drawers_added >= 1);

    let summary = l1_generate(&db, Some("demo_app")).await?;
    assert!(summary.contains("ESSENTIAL STORY"));
    assert!(summary.contains("backend"));
    assert!(summary.contains("Turso"));

    let searcher = Searcher::keyword_only(db.clone());
    let hits = searcher
        .keyword_search("Turso", Some("demo_app"), None, 5)
        .await?;
    assert_eq!(hits.len(), 1);
    assert!(hits[0].content.contains("Turso"));

    let (wings, rooms) = db.taxonomy().await?;
    assert_eq!(wings[0].0, "demo_app");
    assert_eq!(rooms[0].0, "backend");

    Ok(())
}

#[tokio::test]
async fn convo_miner_imports_marked_transcript() -> Result<()> {
    let temp = tempdir()?;
    let convo_dir = temp.path().join("exports");
    fs::create_dir_all(&convo_dir)?;

    fs::write(
        convo_dir.join("session.md"),
        "> user: Why did we move to Turso?\nWe needed local state and simpler deployment.\n\n> assistant: Because vector search and the database now live in one place.\nThat removed an external dependency.\n\n> user: Record that decision please.\nAbsolutely — the system now keeps memory local and simpler to reason about.\n",
    )?;

    let db = AimemDb::memory().await?;
    let miner = ConvoMiner::new(db.clone(), None);
    let stats = miner
        .mine(
            &convo_dir,
            "team_memory",
            "conversations",
            "usage-test",
            0,
            false,
        )
        .await?;

    assert_eq!(stats.files_scanned, 1);
    assert!(stats.drawers_added >= 1);

    let drawers = db
        .fetch_drawers(Some("team_memory"), Some("conversations"), 10)
        .await?;
    assert!(!drawers.is_empty());
    assert!(drawers[0].content.contains("Turso"));

    Ok(())
}

#[tokio::test]
async fn knowledge_graph_round_trip_works() -> Result<()> {
    let db = AimemDb::memory().await?;
    let kg = KnowledgeGraph::new(db);

    let triple_id = kg
        .add_triple("Alice", "works_on", "AiMem", Some("2026-01-01"), None)
        .await?;
    assert!(triple_id.starts_with("t_"));

    let facts = kg.query_entity("Alice", None, "outgoing").await?;
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].subject, "alice");
    assert_eq!(facts[0].predicate, "works_on");
    assert_eq!(facts[0].object, "aimem");
    assert!(facts[0].current);

    let invalidated = kg
        .invalidate("Alice", "works_on", "AiMem", Some("2026-02-01"))
        .await?;
    assert_eq!(invalidated, 1);

    let timeline = kg.timeline(Some("Alice")).await?;
    assert_eq!(timeline.len(), 1);
    assert_eq!(timeline[0].valid_to.as_deref(), Some("2026-02-01"));
    assert!(!timeline[0].current);

    let stats = kg.stats().await?;
    assert_eq!(stats["entities"], 2);
    assert_eq!(stats["triples"], 1);
    assert_eq!(stats["current_facts"], 0);

    Ok(())
}
