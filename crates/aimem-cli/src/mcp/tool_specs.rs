use serde_json::{Value, json};

pub(super) fn tool_specs() -> Vec<Value> {
    vec![
        tool_spec(
            "aimem_status",
            "AiMem overview — mode, total drawers, wing and room counts.",
            json!({ "type": "object", "properties": {} }),
        ),
        tool_spec(
            "aimem_list_wings",
            "List all wings with drawer counts.",
            json!({ "type": "object", "properties": {} }),
        ),
        tool_spec(
            "aimem_list_rooms",
            "List rooms within a wing, or all rooms if no wing is provided.",
            json!({
                "type": "object",
                "properties": {
                    "wing": { "type": "string", "description": "Wing to filter by (optional)." }
                }
            }),
        ),
        tool_spec(
            "aimem_get_taxonomy",
            "Full taxonomy: wing → room → drawer count.",
            json!({ "type": "object", "properties": {} }),
        ),
        tool_spec(
            "aimem_get_aaak_spec",
            "Return the AAAK dialect reference used by AiMem.",
            json!({ "type": "object", "properties": {} }),
        ),
        tool_spec(
            "aimem_search",
            "Search AiMem by keyword in plain mode, or by keyword and vector in RAG mode. RAG falls back to keyword search if the model cannot load.",
            json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "What to search for." },
                    "limit": { "type": "integer", "description": "Max results (default 5)." },
                    "wing": { "type": "string", "description": "Wing filter (optional)." },
                    "room": { "type": "string", "description": "Room filter (optional)." }
                },
                "required": ["query"]
            }),
        ),
        tool_spec(
            "aimem_check_duplicate",
            "Check for exact duplicates in either mode and semantic duplicates in RAG mode.",
            json!({
                "type": "object",
                "properties": {
                    "content": { "type": "string", "description": "Content to check." },
                    "threshold": { "type": "number", "description": "RAG semantic threshold (default 0.9); ignored in plain mode." },
                    "limit": { "type": "integer", "description": "Max matches to return (default 5)." }
                },
                "required": ["content"]
            }),
        ),
        tool_spec(
            "aimem_add_drawer",
            "File verbatim content into AiMem, checking duplicates first.",
            json!({
                "type": "object",
                "properties": {
                    "wing": { "type": "string", "description": "Wing name." },
                    "room": { "type": "string", "description": "Room name." },
                    "content": { "type": "string", "description": "Verbatim drawer content." },
                    "source_file": { "type": "string", "description": "Source file path (optional)." },
                    "added_by": { "type": "string", "description": "Agent/user label (default: mcp)." }
                },
                "required": ["wing", "room", "content"]
            }),
        ),
        tool_spec(
            "aimem_delete_drawer",
            "Delete a drawer by ID.",
            json!({
                "type": "object",
                "properties": {
                    "drawer_id": { "type": "string", "description": "Drawer ID to remove." }
                },
                "required": ["drawer_id"]
            }),
        ),
        tool_spec(
            "codex_record_repo",
            "Record or update a Codex-edited repository profile for future coding context.",
            json!({
                "type": "object",
                "properties": {
                    "repo_path": { "type": "string" },
                    "repo_name": { "type": "string" },
                    "git_remote": { "type": "string" },
                    "git_head": { "type": "string" },
                    "language": { "type": "string" },
                    "summary": { "type": "string" },
                    "repo_root": { "type": "string", "description": "Optional override; otherwise conservatively detected from repo_path." },
                    "manifests": { "type": "array", "items": { "type": "string" } },
                    "test_commands": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["repo_path"]
            }),
        ),
        tool_spec(
            "codex_record_experience",
            "Record a compact reusable coding experience card.",
            json!({
                "type": "object",
                "properties": {
                    "repo_path": { "type": "string" },
                    "repo_name": { "type": "string" },
                    "language": { "type": "string" },
                    "kind": { "type": "string" },
                    "problem": { "type": "string" },
                    "solution": { "type": "string" },
                    "outcome": { "type": "string" },
                    "confidence": { "type": "string" },
                    "details": { "type": "string" },
                    "future_rule": { "type": "string" },
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "source_files": { "type": "array", "items": { "type": "string" } },
                    "commands": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["repo_path", "problem", "solution"]
            }),
        ),
        tool_spec(
            "codex_record_command",
            "Record a verification or diagnostic command as a reusable Codex experience card.",
            json!({
                "type": "object",
                "properties": {
                    "repo_path": { "type": "string" },
                    "repo_name": { "type": "string" },
                    "language": { "type": "string" },
                    "command": { "type": "string" },
                    "cwd": { "type": "string" },
                    "purpose": { "type": "string" },
                    "result": { "type": "string" },
                    "output_summary": { "type": "string" },
                    "tags": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["repo_path", "command"]
            }),
        ),
        tool_spec(
            "codex_record_round_summary",
            "Record a coding-round handoff summary with changed files, tests, and next steps.",
            json!({
                "type": "object",
                "properties": {
                    "repo_path": { "type": "string" },
                    "repo_name": { "type": "string" },
                    "language": { "type": "string" },
                    "summary": { "type": "string" },
                    "changed_files": { "type": "array", "items": { "type": "string" } },
                    "commands": { "type": "array", "items": { "type": "string" } },
                    "next_steps": { "type": "array", "items": { "type": "string" } },
                    "tags": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["repo_path", "summary"]
            }),
        ),
        tool_spec(
            "codex_delete_experience",
            "Delete a private Codex experience card by drawer ID.",
            json!({
                "type": "object",
                "properties": {
                    "drawer_id": { "type": "string", "description": "Codex experience drawer ID to remove." }
                },
                "required": ["drawer_id"]
            }),
        ),
        tool_spec(
            "codex_search_experience",
            "Search private Codex coding experience cards.",
            json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "repo_path": { "type": "string" },
                    "language": { "type": "string" },
                    "kind": { "type": "string" },
                    "limit": { "type": "integer" }
                },
                "required": ["query"]
            }),
        ),
        tool_spec(
            "codex_context",
            "Return repo-prioritized Codex context and relevant coding experiences for a task.",
            json!({
                "type": "object",
                "properties": {
                    "repo_path": { "type": "string" },
                    "task": { "type": "string" },
                    "limit": { "type": "integer" }
                },
                "required": ["repo_path"]
            }),
        ),
    ]
}

fn tool_spec(name: &str, description: &str, input_schema: Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": input_schema,
    })
}
