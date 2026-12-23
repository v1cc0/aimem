use super::*;
use crate::types::ContentPart;
use async_trait::async_trait;
use tempfile::tempdir;

#[derive(Debug)]
struct TestEmbedder;

#[async_trait]
impl Embedder for TestEmbedder {
    async fn embed(
        &self,
        inputs: &[Vec<ContentPart>],
    ) -> Result<Vec<Vec<f32>>, crate::embedder::EmbedError> {
        Ok(inputs
            .iter()
            .map(|parts| {
                let text = parts
                    .iter()
                    .filter_map(ContentPart::as_text)
                    .collect::<Vec<_>>()
                    .join(" ");
                embed_text(&text)
            })
            .collect())
    }

    fn dimension(&self) -> usize {
        2
    }

    fn provider_name(&self) -> &str {
        "test"
    }

    fn model_name(&self) -> &str {
        "test-2d"
    }
}

fn embed_text(text: &str) -> Vec<f32> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("semantic-only") {
        vec![1.0, 0.0]
    } else if lower.contains("alpha-42") || lower.contains("timeout") {
        vec![0.85, 0.15]
    } else {
        vec![0.0, 1.0]
    }
}

#[tokio::test]
async fn keyword_fts_applies_scope_before_limit() -> anyhow::Result<()> {
    let dir = tempdir()?;
    let db = AimemDb::open(dir.path().join("aimem.db")).await?;
    for (id, wing, room, content) in [
        (
            "target",
            "project",
            "decisions",
            "We chose Turso for text search.",
        ),
        ("same_wing", "project", "notes", "Turso Turso Turso Turso"),
        ("same_room", "other", "decisions", "Turso Turso Turso"),
        (
            "unscoped",
            "other",
            "notes",
            "Turso Turso Turso Turso Turso Turso Turso Turso",
        ),
    ] {
        db.insert_drawer(&Drawer::new(id, wing, room, content, "tester"), None)
            .await?;
    }

    let searcher = Searcher::keyword_only(db);
    for (wing, room, expected) in [
        (None, None, "unscoped"),
        (Some("project"), None, "same_wing"),
        (None, Some("decisions"), "same_room"),
        (Some("project"), Some("decisions"), "target"),
    ] {
        // Exercise the FTS branch directly so a keyword fallback cannot hide a failure.
        let hits = searcher.keyword_fts_search("Turso", wing, room, 1).await?;
        assert_eq!(hits.len(), 1, "{wing:?}/{room:?}");
        assert_eq!(hits[0].drawer.id, expected, "{wing:?}/{room:?}");
        assert!(hits[0].score > 0.0);
    }
    Ok(())
}

#[tokio::test]
async fn keyword_search_scored_backfills_missing_fts_rows_on_reopen() -> anyhow::Result<()> {
    let dir = tempdir()?;
    let db_path = dir.path().join("aimem.db");

    let db = AimemDb::open(&db_path).await?;
    let drawer = Drawer::new(
        "drawer_alpha",
        "attachments",
        "subject-1",
        "alpha-42 timeout note for worker restart",
        "tester",
    );
    db.insert_drawer(&drawer, None).await?;

    let conn = db.conn()?;
    conn.execute(
        "DELETE FROM drawers_fts WHERE drawer_id = ?1",
        [drawer.id.as_str()],
    )
    .await?;
    drop(db);

    let db = AimemDb::open(&db_path).await?;
    let searcher = Searcher::keyword_only(db);
    let hits = searcher
        .keyword_search_scored("alpha-42", Some("attachments"), Some("subject-1"), 5)
        .await?;

    assert_eq!(
        hits.first().map(|hit| hit.drawer.id.as_str()),
        Some("drawer_alpha")
    );
    Ok(())
}

#[tokio::test]
async fn hybrid_search_rrf_promotes_exact_keyword_hit_over_semantic_only_hit() -> anyhow::Result<()>
{
    let db = AimemDb::memory().await?;
    let embedder = Arc::new(TestEmbedder);
    let searcher = Searcher::new(db.clone(), embedder);

    let semantic_only = Drawer::new(
        "drawer_semantic",
        "attachments",
        "subject-1",
        "semantic-only memory about retries and restarts",
        "tester",
    );
    db.insert_drawer_with_profile(&semantic_only, Some(&[1.0, 0.0]), "test", "test-2d")
        .await?;

    let keyword_hit = Drawer::new(
        "drawer_keyword",
        "attachments",
        "subject-1",
        "alpha-42 timeout happened after worker restart",
        "tester",
    );
    db.insert_drawer_with_profile(&keyword_hit, Some(&[0.85, 0.15]), "test", "test-2d")
        .await?;

    let hits = searcher
        .hybrid_search(
            "alpha-42 timeout",
            Some("attachments"),
            Some("subject-1"),
            5,
        )
        .await?;

    assert_eq!(
        hits.first().map(|hit| hit.drawer.id.as_str()),
        Some("drawer_keyword")
    );
    Ok(())
}

#[tokio::test]
async fn keyword_search_scored_uses_cjk_ngram_fallback_when_fts_has_no_phrase_hit()
-> anyhow::Result<()> {
    let db = AimemDb::memory().await?;
    let target = Drawer::new(
        "drawer_cjk_target",
        "attachments",
        "subject-1",
        "文档里的项目代号是青竹。",
        "tester",
    );
    db.insert_drawer(&target, None).await?;
    let distractor = Drawer::new(
        "drawer_cjk_distractor",
        "attachments",
        "subject-1",
        "扫描PDF里的预约时间是6月18日早上九点半。",
        "tester",
    );
    db.insert_drawer(&distractor, None).await?;

    let searcher = Searcher::keyword_only(db);
    let hits = searcher
        .keyword_search_scored(
            "文档里的项目代号是什么？",
            Some("attachments"),
            Some("subject-1"),
            5,
        )
        .await?;

    assert_eq!(
        hits.first().map(|hit| hit.drawer.id.as_str()),
        Some("drawer_cjk_target")
    );
    Ok(())
}

#[tokio::test]
async fn keyword_search_scored_uses_japanese_ngram_fallback_when_fts_has_no_phrase_hit()
-> anyhow::Result<()> {
    let db = AimemDb::memory().await?;
    let target = Drawer::new(
        "drawer_ja_target",
        "attachments",
        "subject-1",
        "資料のプロジェクト名は北風ノート。",
        "tester",
    );
    db.insert_drawer(&target, None).await?;
    let distractor = Drawer::new(
        "drawer_ja_distractor",
        "attachments",
        "subject-1",
        "レシートのアレルギー欄にはピーナッツ抜きと書かれている。",
        "tester",
    );
    db.insert_drawer(&distractor, None).await?;

    let searcher = Searcher::keyword_only(db);
    let hits = searcher
        .keyword_search_scored(
            "資料のプロジェクト名は何ですか？",
            Some("attachments"),
            Some("subject-1"),
            5,
        )
        .await?;

    assert_eq!(
        hits.first().map(|hit| hit.drawer.id.as_str()),
        Some("drawer_ja_target")
    );
    Ok(())
}

#[tokio::test]
async fn delete_drawer_removes_keyword_hits_from_fts_sidecar() -> anyhow::Result<()> {
    let db = AimemDb::memory().await?;
    let drawer = Drawer::new(
        "drawer_delete",
        "attachments",
        "subject-1",
        "remove alpha-42 from keyword index",
        "tester",
    );
    db.insert_drawer(&drawer, None).await?;

    let searcher = Searcher::keyword_only(db.clone());
    assert!(
        !searcher
            .keyword_search_scored("alpha-42", Some("attachments"), Some("subject-1"), 5)
            .await?
            .is_empty()
    );

    assert!(db.delete_drawer("drawer_delete").await?);
    assert!(
        searcher
            .keyword_search_scored("alpha-42", Some("attachments"), Some("subject-1"), 5)
            .await?
            .is_empty()
    );
    Ok(())
}
