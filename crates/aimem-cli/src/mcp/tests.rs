use super::*;
use aimem_core::{ContentPart, Drawer, db::DbError, embedder::EmbedError, search::SearchError};
use std::{future::Future, pin::Pin};

mod code_tools;

struct TestEmbedder {
    fail: bool,
}

impl Embedder for TestEmbedder {
    fn embed<'a, 'b, 'async_trait>(
        &'a self,
        inputs: &'b [Vec<ContentPart>],
    ) -> Pin<Box<dyn Future<Output = Result<Vec<Vec<f32>>, EmbedError>> + Send + 'async_trait>>
    where
        'a: 'async_trait,
        'b: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            if self.fail {
                return Err(EmbedError::Local(anyhow::anyhow!("test inference failure")));
            }
            Ok(vec![vec![1.0, 0.0]; inputs.len()])
        })
    }

    fn dimension(&self) -> usize {
        2
    }

    fn provider_name(&self) -> &str {
        "test"
    }

    fn model_name(&self) -> &str {
        "fixed"
    }
}

async fn test_state() -> ServerState {
    let db = AimemDb::memory()
        .await
        .expect("failed to open test database");
    let mut state = ServerState::new(db, PathBuf::from(":memory:"), Mode::Plain, false);
    state.load_embedder = || panic!("this test must not load an embedder");
    state
}

async fn test_state_with_embedder(fail: bool) -> ServerState {
    let mut state = test_state().await;
    state.mode = Mode::Rag;
    state.load_embedder = if fail {
        || Ok(Arc::new(TestEmbedder { fail: true }))
    } else {
        || Ok(Arc::new(TestEmbedder { fail: false }))
    };
    state
}

async fn seed_drawer(state: &ServerState) -> String {
    let drawer = Drawer::new(
        "drawer_mcp_test_001",
        "demo_app",
        "backend",
        "Turso keeps AiMem local and searchable.",
        "test",
    )
    .with_source_file("README.md")
    .with_filed_at("2026-04-07T00:00:00Z");
    let id = drawer.id.clone();
    state
        .db
        .insert_drawer(&drawer, None)
        .await
        .expect("failed to insert drawer");
    id
}

async fn call_tool(state: &ServerState, name: &str, arguments: Value) -> Value {
    let request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": name,
            "arguments": arguments,
        }
    });
    let response = handle_request(state, request)
        .await
        .expect("missing response");
    let payload = response["result"]["content"][0]["text"]
        .as_str()
        .expect("missing tool text");
    serde_json::from_str(payload).expect("payload should be JSON")
}

#[test]
fn slugish_preserves_interior_underscores_and_allows_empty_output() {
    assert_eq!(slugish("_A-é--B_"), "a____b");
    assert_eq!(slugish("中文"), "");
    assert_eq!(slugish("123"), "123");
}

#[test]
fn codex_experience_id_preserves_slug_and_digest() {
    let arguments = json!({ "problem": "Problem", "solution": "Solution" });
    assert_eq!(
        codex::codex_experience_id("_A-é--B_", "/tmp/demo", arguments.as_object().unwrap()),
        "codex_a____b_cd28417c51448a69a6ee41e3"
    );
}

#[tokio::test]
async fn codes_add_drawer_checks_portable_wing_and_room_before_scoped_dedup() -> Result<()> {
    let mut state = test_state().await;
    state.codes = true;
    let source = "aimem-project:11111111-1111-0111-8111-111111111111";
    let wing = "pi_11111111111101118111111111111111";
    let other_wing = "pi_22222222222222222222222222222222";
    let content = "same content";

    for room in ["experience", "commits"] {
        let added = state
            .tool_add_drawer(wing, room, content, Some(source), None)
            .await?;
        assert_eq!(added["added"], true);
        let duplicate = state
            .tool_add_drawer(wing, room, content, Some(source), None)
            .await?;
        assert_eq!(duplicate["duplicate"], true);
    }
    for (wing, room) in [(wing, "other"), (other_wing, "experience")] {
        let err = state
            .tool_add_drawer(wing, room, content, Some(source), None)
            .await
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "Codes writes require a matching portable Wing and Room",
            "{wing}/{room}"
        );
    }
    let other_project = state
        .tool_add_drawer(
            other_wing,
            "experience",
            content,
            Some("aimem-project:22222222-2222-2222-2222-222222222222"),
            None,
        )
        .await?;
    assert_eq!(other_project["added"], true);
    assert_eq!(state.db.drawer_count().await?, 3);
    Ok(())
}

#[tokio::test]
async fn initialize_returns_capabilities() {
    let state = test_state().await;
    let request = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} });
    let response = handle_request(&state, request)
        .await
        .expect("missing response");

    assert_eq!(response["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(response["result"]["serverInfo"]["name"], "aimem");
}

#[tokio::test]
async fn tools_list_exposes_current_names_and_rejects_old_code_names() {
    let state = test_state().await;
    let request = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} });
    let response = handle_request(&state, request)
        .await
        .expect("missing response");
    let tools = response["result"]["tools"]
        .as_array()
        .expect("tools should be an array");
    let names: Vec<_> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();

    assert!(names.contains(&"aimem_status"));
    assert!(names.contains(&"aimem_search"));
    assert!(names.contains(&"aimem_check_duplicate"));
    assert!(names.contains(&"aimem_add_drawer"));
    assert!(names.contains(&"aimem_delete_drawer"));
    let mut code_names: Vec<_> = names
        .into_iter()
        .filter(|name| !name.starts_with("aimem_"))
        .collect();
    code_names.sort_unstable();
    assert_eq!(
        code_names,
        [
            "code_context",
            "code_delete_experience",
            "code_record_command",
            "code_record_experience",
            "code_record_repo",
            "code_record_round_summary",
            "code_search_experience",
        ]
    );

    for name in code_names {
        let old_name = name.replacen("code_", "codex_", 1);
        let request = json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": old_name, "arguments": {}}
        });
        let response = handle_request(&state, request)
            .await
            .expect("missing response");
        assert_eq!(response["error"]["code"], -32601);
        assert_eq!(
            response["error"]["message"],
            format!("Unknown tool: {old_name}")
        );
    }
}

#[tokio::test]
async fn plain_search_returns_scoped_keyword_hits_and_successful_misses() {
    let state = test_state().await;
    let id = seed_drawer(&state).await;

    let parsed = call_tool(
        &state,
        "aimem_search",
        json!({ "query": "Turso", "wing": "demo_app", "room": "backend", "limit": 1 }),
    )
    .await;

    assert_eq!(parsed["strategy"], "keyword");
    assert_eq!(parsed["limit"], 1);
    assert_eq!(parsed["results"].as_array().unwrap().len(), 1);
    assert_eq!(parsed["results"][0]["id"], id);
    assert_eq!(parsed["results"][0]["wing"], "demo_app");
    assert_eq!(parsed["results"][0]["room"], "backend");
    assert!(parsed.get("semantic_error").is_none());

    for (query, wing, room) in [
        ("zzzzzz", "demo_app", "backend"),
        ("Turso", "other", "backend"),
        ("Turso", "demo_app", "other"),
    ] {
        let miss = call_tool(
            &state,
            "aimem_search",
            json!({ "query": query, "wing": wing, "room": room }),
        )
        .await;
        assert_eq!(miss["strategy"], "none", "{query}/{wing}/{room}: {miss}");
        assert_eq!(miss["results"], json!([]));
        assert!(miss.get("semantic_error").is_none());
    }
}

#[tokio::test]
async fn rag_search_loads_embedder_lazily_and_finds_vector_hits() {
    let mut state = test_state_with_embedder(false).await;
    let drawer = Drawer::new("vector_hit", "demo_app", "backend", "Existing text", "test");
    state
        .db
        .insert_drawer_with_profile(&drawer, Some(&[1.0, 0.0]), "test", "fixed")
        .await
        .unwrap();

    let status = call_tool(&state, "aimem_status", json!({})).await;
    assert_eq!(status["mode"], "rag");
    assert!(state.embedder.lock().await.is_none());

    for _ in 0..2 {
        let parsed = call_tool(
            &state,
            "aimem_search",
            json!({ "query": "zzzzzz", "wing": "demo_app", "room": "backend" }),
        )
        .await;
        assert_eq!(parsed["strategy"], "hybrid");
        assert_eq!(parsed["results"].as_array().unwrap().len(), 1);
        assert_eq!(parsed["results"][0]["id"], drawer.id);
        assert_eq!(parsed["results"][0]["semantic_similarity"], 1.0);
        state.load_embedder = || panic!("the loaded embedder must be reused");
    }
}

#[tokio::test]
async fn status_tool_reports_counts() {
    let state = test_state().await;
    seed_drawer(&state).await;

    let parsed = call_tool(&state, "aimem_status", json!({})).await;

    assert_eq!(parsed["mode"], "plain");
    assert_eq!(parsed["total_drawers"], 1);
    assert_eq!(parsed["wings"]["demo_app"], 1);
    assert_eq!(parsed["rooms"]["backend"], 1);
    assert_eq!(parsed["embedding_profile"]["provider"], Value::Null);
    assert_eq!(parsed["embedding_profile"]["model"], Value::Null);
    assert_eq!(parsed["embedding_profile"]["dimension"], Value::Null);
}

#[tokio::test]
async fn check_duplicate_reports_exact_match() {
    let state = test_state().await;
    seed_drawer(&state).await;

    let parsed = call_tool(
        &state,
        "aimem_check_duplicate",
        json!({ "content": "Turso keeps AiMem local and searchable." }),
    )
    .await;

    assert_eq!(parsed["is_duplicate"], true);
    assert_eq!(
        parsed["exact_matches"]
            .as_array()
            .expect("exact array")
            .len(),
        1
    );
}

#[tokio::test]
async fn plain_add_drawer_stores_text_and_preserves_the_embedding_profile() {
    let state = test_state().await;
    let drawer = Drawer::new("existing", "demo_app", "backend", "Existing text", "test");
    state
        .db
        .insert_drawer_with_profile(&drawer, Some(&[1.0, 0.0]), "test", "fixed")
        .await
        .unwrap();
    let content = "We chose Turso so the memory system stays local.";
    let duplicates = call_tool(
        &state,
        "aimem_check_duplicate",
        json!({ "content": content }),
    )
    .await;
    assert_eq!(duplicates["is_duplicate"], false);
    assert_eq!(duplicates["exact_matches"], json!([]));
    assert_eq!(duplicates["semantic_matches"], json!([]));

    let arguments = json!({
        "wing": "demo_app", "room": "decisions", "content": content, "source_file": "DECISIONS.md",
    });
    let parsed = call_tool(&state, "aimem_add_drawer", arguments.clone()).await;
    assert_eq!(parsed["added"], true);
    assert_eq!(parsed["duplicate"], false);
    assert_eq!(parsed["embedding_stored"], false);
    assert_eq!(parsed.get("embedding_error"), Some(&Value::Null));
    assert_eq!(parsed["drawer"]["content"], content);

    let conn = state.db.conn().unwrap();
    let mut rows = conn
        .query(
            "SELECT embedding FROM drawers WHERE content = ?1",
            [content],
        )
        .await
        .unwrap();
    let stored = rows.next().await.unwrap().expect("new drawer persisted");
    assert!(matches!(stored.get_value(0).unwrap(), turso::Value::Null));
    drop(rows);

    let duplicate = call_tool(&state, "aimem_add_drawer", arguments).await;
    assert_eq!(duplicate["added"], false);
    assert_eq!(
        duplicate["matches"]["exact_matches"][0]["id"],
        parsed["drawer"]["id"]
    );
    let status = call_tool(&state, "aimem_status", json!({})).await;
    assert_eq!(status["total_drawers"], 2);
    assert_eq!(status["mode"], "plain");
    assert_eq!(
        status["embedding_profile"],
        json!({ "provider": "test", "model": "fixed", "dimension": 2 })
    );
}

#[tokio::test]
async fn add_drawer_stores_text_without_changing_incompatible_embedding_profile() {
    for (vector, model, expected_error) in [
        (&[1.0, 0.0][..], "other", "Embedding model mismatch"),
        (
            &[1.0, 0.0, 0.0][..],
            "fixed",
            "Embedding dimension mismatch",
        ),
    ] {
        let state = test_state_with_embedder(false).await;
        let existing = Drawer::new("existing", "demo_app", "backend", "Existing text", "test");
        assert!(
            state
                .db
                .insert_drawer_with_profile(&existing, Some(vector), "test", model)
                .await
                .unwrap()
        );
        let profile = state.db.embedding_profile().await.unwrap();
        let content = "新的有效文字";

        let reply = call_tool(
            &state,
            "aimem_add_drawer",
            json!({
                "wing": "demo_app", "room": "backend", "content": content,
            }),
        )
        .await;

        assert_eq!(reply["added"], true);
        assert_eq!(reply["duplicate"], false);
        assert_eq!(reply["drawer"]["content"], content);
        assert_eq!(reply["embedding_stored"], false);
        assert!(
            reply["embedding_error"]
                .as_str()
                .unwrap()
                .contains(expected_error)
        );
        assert_eq!(state.db.embedding_profile().await.unwrap(), profile);

        let conn = state.db.conn().unwrap();
        let mut rows = conn
            .query(
                "SELECT embedding FROM drawers WHERE content = ?1",
                [content],
            )
            .await
            .unwrap();
        let stored = rows.next().await.unwrap().expect("new drawer persisted");
        assert!(matches!(stored.get_value(0).unwrap(), turso::Value::Null));
    }
}

#[tokio::test]
async fn add_drawer_stores_text_on_inference_failure_and_preserves_exact_dedup() {
    let state = test_state_with_embedder(true).await;
    let content = "Save text when embedding inference fails.";

    let reply = state
        .tool_add_drawer("demo_app", "backend", content, None, None)
        .await
        .unwrap();
    assert_eq!(reply["added"], true);
    assert_eq!(reply["embedding_stored"], false);
    assert!(
        reply["embedding_error"]
            .as_str()
            .unwrap()
            .contains("test inference failure")
    );

    let duplicate = state
        .tool_add_drawer("demo_app", "other", content, None, None)
        .await
        .unwrap();
    assert_eq!(duplicate["added"], false);
    assert_eq!(duplicate["duplicate"], true);
    assert_eq!(
        duplicate["matches"]["exact_matches"][0]["id"],
        reply["drawer"]["id"]
    );
    assert_eq!(state.db.drawer_count().await.unwrap(), 1);
}

#[tokio::test]
async fn add_drawer_preserves_semantic_dedup_with_compatible_embeddings() {
    let state = test_state_with_embedder(false).await;
    let reply = state
        .tool_add_drawer("demo_app", "backend", "First text", None, None)
        .await
        .unwrap();
    assert_eq!(reply["added"], true);
    assert_eq!(reply["embedding_stored"], true);
    assert_eq!(reply["embedding_error"], Value::Null);

    let duplicate = state
        .tool_add_drawer(
            "another_app",
            "other",
            "Different text, same vector",
            None,
            None,
        )
        .await
        .unwrap();
    assert_eq!(duplicate["added"], false);
    assert_eq!(duplicate["duplicate"], true);
    assert_eq!(
        duplicate["matches"]["semantic_matches"][0]["id"],
        reply["drawer"]["id"]
    );
    assert_eq!(state.db.drawer_count().await.unwrap(), 1);
}

#[tokio::test]
async fn add_drawer_propagates_database_failure_during_semantic_dedup() {
    let state = test_state_with_embedder(false).await;
    state
        .db
        .conn()
        .unwrap()
        .execute(
            "INSERT INTO aimem_meta (key, value) VALUES ('embedding_dim', 'invalid')",
            (),
        )
        .await
        .unwrap();

    let err = state
        .tool_add_drawer("demo_app", "backend", "New text", None, None)
        .await
        .unwrap_err();

    assert!(matches!(
        err.downcast_ref::<SearchError>(),
        Some(SearchError::Db(DbError::Conversion(_)))
    ));
    assert_eq!(state.db.drawer_count().await.unwrap(), 0);
}

#[tokio::test]
async fn delete_drawer_removes_existing_row() {
    let state = test_state().await;
    let drawer_id = seed_drawer(&state).await;

    let parsed = call_tool(
        &state,
        "aimem_delete_drawer",
        json!({ "drawer_id": drawer_id }),
    )
    .await;

    assert_eq!(parsed["deleted"], true);
    assert_eq!(state.db.drawer_count().await.expect("drawer count"), 0);
}
