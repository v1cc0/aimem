use std::fs;

use super::*;
use crate::mcp::codex::{CODEX_EXPERIENCE_WING, CODEX_INCIDENT_WING};

#[tokio::test]
async fn codex_record_repo_upserts_profile() {
    let state = test_state().await;

    let first = call_tool(
        &state,
        "codex_record_repo",
        json!({
            "repo_path": "/tmp/demo",
            "repo_name": "demo",
            "language": "rust",
            "summary": "Private MCP test repo."
        }),
    )
    .await;
    let second = call_tool(
        &state,
        "codex_record_repo",
        json!({
            "repo_path": "/tmp/demo",
            "repo_name": "demo",
            "language": "rust",
            "summary": "Updated profile."
        }),
    )
    .await;

    assert_eq!(first["recorded"], true);
    assert_eq!(second["recorded"], true);
    assert_eq!(state.db.drawer_count().await.expect("drawer count"), 1);
    assert!(
        second["drawer"]["content"]
            .as_str()
            .expect("content")
            .contains("Updated profile")
    );
}

#[tokio::test]
async fn codex_record_repo_detects_conservative_repo_profile() {
    let state = test_state().await;
    let temp = tempfile::tempdir().expect("failed to create temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(root.join(".git").join("refs").join("heads")).expect("create git dirs");
    fs::write(root.join("Cargo.toml"), "[package]\nname = \"demo\"\n").expect("write manifest");
    fs::write(root.join(".git").join("HEAD"), "ref: refs/heads/main\n").expect("write head");
    fs::write(
        root.join(".git").join("refs").join("heads").join("main"),
        "0123456789abcdef0123456789abcdef01234567\n",
    )
    .expect("write ref");
    fs::write(
        root.join(".git").join("config"),
        "[remote \"origin\"]\n\turl = git@example.test:demo/repo.git\n",
    )
    .expect("write config");

    let parsed = call_tool(
        &state,
        "codex_record_repo",
        json!({ "repo_path": root.join("src").display().to_string() }),
    )
    .await;
    let content = parsed["drawer"]["content"].as_str().expect("content");

    assert!(content.contains("repo_root:"));
    assert!(content.contains("language: rust"));
    assert!(content.contains("git_remote: git@example.test:demo/repo.git"));
    assert!(content.contains("refs/heads/main"));
    assert!(content.contains("manifests:\n  - Cargo.toml"));
    assert!(content.contains("test_commands:\n  - cargo test"));
}
#[tokio::test]
async fn rag_mode_keeps_codex_record_and_search_keyword_only() {
    let mut state = test_state().await;
    state.mode = Mode::Rag;

    let recorded = call_tool(
        &state,
        "codex_record_experience",
        json!({
            "repo_path": "/tmp/aimem",
            "repo_name": "aimem",
            "language": "rust",
            "kind": "dependency",
            "problem": "Turso 0.6.1 requires the fts feature for USING fts indexes.",
            "solution": "Enable the turso fts feature explicitly when default features are disabled.",
            "outcome": "MCP tests pass again.",
            "confidence": "high",
            "source_files": ["Cargo.toml"],
            "commands": ["cargo test -p aimem-mcp"]
        }),
    )
    .await;

    assert_eq!(recorded["recorded"], true);
    assert_eq!(recorded["drawer"]["wing"], CODEX_EXPERIENCE_WING);

    let found = call_tool(
        &state,
        "codex_search_experience",
        json!({
            "query": "Turso fts feature",
            "repo_path": "/tmp/aimem",
            "language": "rust",
            "kind": "dependency",
            "limit": 3
        }),
    )
    .await;

    let results = found["results"].as_array().expect("results array");
    assert_eq!(results.len(), 1);
    assert!(
        results[0]["content"]
            .as_str()
            .expect("content")
            .contains("fts feature")
    );
}

#[tokio::test]
async fn codex_record_experience_deduplicates_by_stable_fingerprint() {
    let state = test_state().await;
    let args = json!({
        "repo_path": "/tmp/aimem",
        "language": "rust",
        "kind": "testing",
        "problem": "MCP handlers need stable duplicate checks.",
        "solution": "Hash repo, kind, problem, and solution instead of timestamped content.",
        "outcome": "First write wins."
    });

    let first = call_tool(&state, "codex_record_experience", args.clone()).await;
    let second = call_tool(&state, "codex_record_experience", args).await;

    assert_eq!(first["recorded"], true);
    assert_eq!(second["recorded"], false);
    assert_eq!(second["duplicate"], true);
    assert_eq!(first["fingerprint"], second["fingerprint"]);
    assert_eq!(state.db.drawer_count().await.expect("drawer count"), 1);
}
#[tokio::test]
async fn codex_context_returns_profile_and_relevant_experience() {
    let state = test_state().await;

    call_tool(
        &state,
        "codex_record_repo",
        json!({
            "repo_path": "/tmp/context-demo",
            "repo_name": "context-demo",
            "language": "rust",
            "summary": "Demo repo profile."
        }),
    )
    .await;
    call_tool(
        &state,
        "codex_record_experience",
        json!({
            "repo_path": "/tmp/context-demo",
            "language": "rust",
            "kind": "testing",
            "problem": "MCP handlers need regression tests.",
            "solution": "Call tools through JSON-RPC helper tests.",
            "outcome": "Tool payloads are verified."
        }),
    )
    .await;

    let context = call_tool(
        &state,
        "codex_context",
        json!({
            "repo_path": "/tmp/context-demo",
            "task": "MCP regression tests",
            "limit": 5
        }),
    )
    .await;

    assert_eq!(
        context["repo_profile"].as_array().expect("profiles").len(),
        1
    );
    assert_eq!(
        context["relevant_experiences"]
            .as_array()
            .expect("experiences")
            .len(),
        1
    );
}

#[tokio::test]
async fn codex_record_command_is_searchable() {
    let state = test_state().await;

    let recorded = call_tool(
        &state,
        "codex_record_command",
        json!({
            "repo_path": "/tmp/aimem",
            "language": "rust",
            "command": "cargo test -p aimem-mcp",
            "cwd": "/tmp/aimem",
            "purpose": "Verify MCP tool handlers",
            "result": "passed",
            "output_summary": "13 tests passed"
        }),
    )
    .await;

    assert_eq!(recorded["recorded"], true);
    let content = recorded["drawer"]["content"].as_str().expect("content");
    assert!(content.contains("kind: command"));
    assert!(content.contains("commands:\n  - cargo test -p aimem-mcp"));
    assert!(
        content.contains(
            "Details:\ncwd: /tmp/aimem\npurpose: Verify MCP tool handlers\nresult: passed"
        )
    );

    let found = call_tool(
        &state,
        "codex_search_experience",
        json!({
            "query": "cargo test aimem mcp",
            "repo_path": "/tmp/aimem",
            "kind": "command",
            "limit": 3
        }),
    )
    .await;
    assert_eq!(found["results"].as_array().expect("results").len(), 1);
}

#[tokio::test]
async fn codex_record_command_preserves_explicit_commands_and_details() {
    let state = test_state().await;
    let recorded = call_tool(
        &state,
        "codex_record_command",
        json!({
            "repo_path": "/tmp/aimem",
            "command": "cargo test",
            "commands": ["cargo fmt --check"],
            "details": "Supplied details"
        }),
    )
    .await;

    let content = recorded["drawer"]["content"].as_str().expect("content");
    assert!(content.contains("commands:\n  - cargo fmt --check"));
    assert!(content.contains("Details:\nSupplied details"));
    assert!(!content.contains("  - cargo test"));
    assert!(!content.contains("cwd:"));
}

#[tokio::test]
async fn codex_record_round_summary_is_searchable() {
    let state = test_state().await;

    let recorded = call_tool(
        &state,
        "codex_record_round_summary",
        json!({
            "repo_path": "/tmp/aimem",
            "language": "rust",
            "summary": "Implemented private MCP command and round summary tools.",
            "changed_files": ["crates/aimem-cli/src/mcp/mod.rs"],
            "commands": ["cargo test -p aimem-cli"],
            "next_steps": ["Add smoke-test examples"]
        }),
    )
    .await;

    assert_eq!(recorded["recorded"], true);
    let content = recorded["drawer"]["content"].as_str().expect("content");
    assert!(content.contains("kind: round_summary"));
    assert!(content.contains("changed_files:"));
    assert!(content.contains("next_steps:\n  - Add smoke-test examples"));
    assert!(content.contains("Details:\nsummary: Implemented private MCP command and round summary tools.\nnext_steps:\n- Add smoke-test examples"));
    assert_eq!(recorded["repo_path"], "/tmp/aimem");

    let found = call_tool(
        &state,
        "codex_search_experience",
        json!({
            "query": "private MCP command round summary",
            "repo_path": "/tmp/aimem",
            "kind": "round_summary",
            "limit": 3
        }),
    )
    .await;
    assert_eq!(found["results"].as_array().expect("results").len(), 1);
}

#[tokio::test]
async fn codex_command_fingerprint_skips_replay_but_records_changed_result() {
    let state = test_state().await;
    let base = json!({
        "repo_path": "/tmp/aimem",
        "language": "rust",
        "command": "cargo test -p aimem-mcp",
        "purpose": "Verify MCP tool handlers",
        "result": "passed"
    });
    let changed = json!({
        "repo_path": "/tmp/aimem",
        "language": "rust",
        "command": "cargo test -p aimem-mcp",
        "purpose": "Verify MCP tool handlers",
        "result": "failed"
    });

    let first = call_tool(&state, "codex_record_command", base.clone()).await;
    let replay = call_tool(&state, "codex_record_command", base).await;
    let changed = call_tool(&state, "codex_record_command", changed).await;

    assert_eq!(first["recorded"], true);
    assert_eq!(replay["recorded"], false);
    assert_eq!(replay["duplicate"], true);
    assert_ne!(first["fingerprint"], changed["fingerprint"]);
    assert_eq!(changed["recorded"], true);
    assert_eq!(state.db.drawer_count().await.expect("drawer count"), 2);
}

#[tokio::test]
async fn codex_round_summary_fingerprint_skips_replay_but_records_changed_summary() {
    let state = test_state().await;
    let base = json!({
        "repo_path": "/tmp/aimem",
        "language": "rust",
        "summary": "Implemented command records.",
        "commands": ["cargo test -p aimem-mcp"]
    });
    let changed = json!({
        "repo_path": "/tmp/aimem",
        "language": "rust",
        "summary": "Implemented command records and smoke docs.",
        "commands": ["cargo test -p aimem-mcp"]
    });

    let first = call_tool(&state, "codex_record_round_summary", base.clone()).await;
    let replay = call_tool(&state, "codex_record_round_summary", base).await;
    let changed = call_tool(&state, "codex_record_round_summary", changed).await;

    assert_eq!(first["recorded"], true);
    assert_eq!(replay["recorded"], false);
    assert_eq!(replay["duplicate"], true);
    assert_ne!(first["fingerprint"], changed["fingerprint"]);
    assert_eq!(changed["recorded"], true);
    assert_eq!(state.db.drawer_count().await.expect("drawer count"), 2);
}
#[tokio::test]
async fn codex_context_ranks_same_repo_and_incidents_first() {
    let state = test_state().await;

    call_tool(
        &state,
        "codex_record_repo",
        json!({
            "repo_path": "/tmp/ranked",
            "repo_name": "ranked",
            "language": "rust",
            "summary": "Ranking demo."
        }),
    )
    .await;
    call_tool(
        &state,
        "codex_record_experience",
        json!({
            "repo_path": "/tmp/other",
            "language": "rust",
            "kind": "testing",
            "problem": "MCP ranking regression tests need helpers.",
            "solution": "Use another repo to ensure same-repo boost wins."
        }),
    )
    .await;
    call_tool(
        &state,
        "codex_record_experience",
        json!({
            "repo_path": "/tmp/ranked",
            "language": "rust",
            "kind": "testing",
            "problem": "MCP ranking regression tests need helpers.",
            "solution": "Same repo records should outrank cross-repo records."
        }),
    )
    .await;
    call_tool(
        &state,
        "codex_record_experience",
        json!({
            "repo_path": "/tmp/ranked",
            "language": "rust",
            "kind": "incident",
            "problem": "MCP ranking regression tests failed before handoff.",
            "solution": "Surface incidents before ordinary experience cards."
        }),
    )
    .await;

    let context = call_tool(
        &state,
        "codex_context",
        json!({
            "repo_path": "/tmp/ranked",
            "task": "MCP ranking regression tests",
            "limit": 5
        }),
    )
    .await;
    let experiences = context["relevant_experiences"]
        .as_array()
        .expect("experiences");

    assert!(experiences.len() >= 2);
    assert_eq!(experiences[0]["wing"], CODEX_INCIDENT_WING);
    assert!(
        experiences[0]["content"]
            .as_str()
            .expect("content")
            .contains("/tmp/ranked")
    );
    assert!(
        experiences[1]["content"]
            .as_str()
            .expect("content")
            .contains("/tmp/ranked")
    );
}

#[tokio::test]
async fn codex_delete_experience_removes_card() {
    let state = test_state().await;

    let recorded = call_tool(
        &state,
        "codex_record_experience",
        json!({
            "repo_path": "/tmp/delete-demo",
            "kind": "testing",
            "problem": "Temporary Codex memory needs cleanup.",
            "solution": "Delete it by drawer ID."
        }),
    )
    .await;
    let drawer_id = recorded["drawer"]["id"].as_str().expect("drawer id");

    let deleted = call_tool(
        &state,
        "codex_delete_experience",
        json!({ "drawer_id": drawer_id }),
    )
    .await;

    assert_eq!(deleted["deleted"], true);
    assert_eq!(state.db.drawer_count().await.expect("drawer count"), 0);
}
