use aimem_core::{Drawer, Searcher};
use anyhow::Result;
use chrono::Utc;
use serde_json::{Map, Value, json};

use super::codex::*;
use super::memory_tools::drawer_to_json;
use super::{ServerState, positive_usize, required_str};

impl ServerState {
    pub(super) async fn tool_codex_delete_experience(&self, drawer_id: &str) -> Result<Value> {
        let deleted = self.db.delete_drawer(drawer_id).await?;
        Ok(json!({
            "deleted": deleted,
            "drawer_id": drawer_id,
            "scope": "codex_experience",
        }))
    }

    pub(super) async fn tool_codex_record_repo(
        &self,
        arguments: &Map<String, Value>,
    ) -> Result<Value> {
        let repo_path = required_str(arguments, "repo_path")?;
        let detected = detect_repo_profile(repo_path);
        let profile = merge_detected_repo_profile(arguments, detected);
        let filed_at = Utc::now().to_rfc3339();
        let content = format_codex_card(
            "repo_profile",
            repo_path,
            &profile,
            &[
                "repo_name",
                "repo_root",
                "git_remote",
                "git_head",
                "language",
                "summary",
            ],
            &filed_at,
        );
        let id = codex_stable_id("repo", repo_path);
        let _ = self.db.delete_drawer(&id).await?;
        let drawer = Drawer::new(id, CODEX_REPO_WING, "repo_profile", content, "codex_mcp")
            .with_source_file(repo_path)
            .with_filed_at(filed_at);
        let inserted = self.db.insert_drawer(&drawer, None).await?;

        Ok(json!({
            "recorded": inserted,
            "updated": true,
            "drawer": drawer_to_json(drawer),
        }))
    }

    pub(super) async fn tool_codex_record_experience(
        &self,
        arguments: &Map<String, Value>,
    ) -> Result<Value> {
        let repo_path = required_str(arguments, "repo_path")?;
        let kind = arguments
            .get("kind")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .unwrap_or("experience");
        let room = codex_room_for_kind(kind);
        let wing = if kind == "incident" {
            CODEX_INCIDENT_WING
        } else {
            CODEX_EXPERIENCE_WING
        };
        let filed_at = Utc::now().to_rfc3339();
        let content = format_codex_card(
            kind,
            repo_path,
            arguments,
            &[
                "repo_name",
                "language",
                "problem",
                "solution",
                "outcome",
                "confidence",
                "future_rule",
                "cwd",
                "purpose",
                "result",
                "output_summary",
                "summary",
            ],
            &filed_at,
        );
        let id = codex_experience_id(kind, repo_path, arguments);
        if self.db.drawer_exists(&id).await? {
            return Ok(json!({
                "recorded": false,
                "duplicate": true,
                "drawer_id": id,
                "fingerprint": codex_experience_fingerprint(kind, repo_path, arguments),
            }));
        }

        let drawer = Drawer::new(id, wing, room, content, "codex_mcp")
            .with_source_file(repo_path)
            .with_filed_at(filed_at);
        let inserted = self.db.insert_drawer(&drawer, None).await?;

        Ok(json!({
            "recorded": inserted,
            "duplicate": false,
            "drawer": drawer_to_json(drawer),
            "fingerprint": codex_experience_fingerprint(kind, repo_path, arguments),
        }))
    }

    pub(super) async fn tool_codex_record_command(
        &self,
        mut arguments: Map<String, Value>,
    ) -> Result<Value> {
        let repo_path = required_str(&arguments, "repo_path")?;
        let command = required_str(&arguments, "command")?;
        let purpose = arguments
            .get("purpose")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .unwrap_or("Verification command");
        let result = arguments
            .get("result")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .unwrap_or("recorded");

        let problem = format!("Command: {command}");
        let solution = format!("{purpose} -> {result}");
        let outcome = result.to_owned();
        let commands = (!arguments.contains_key("commands")).then(|| json!([command]));
        let details = (!arguments.contains_key("details")).then(|| {
            format!(
                "cwd: {}\npurpose: {purpose}\nresult: {result}",
                arguments
                    .get("cwd")
                    .and_then(Value::as_str)
                    .unwrap_or(repo_path),
            )
        });

        arguments.insert("kind".to_string(), Value::String("command".to_string()));
        arguments.insert("problem".to_string(), Value::String(problem));
        arguments.insert("solution".to_string(), Value::String(solution));
        arguments.insert("outcome".to_string(), Value::String(outcome));
        if let Some(commands) = commands {
            arguments.insert("commands".to_string(), commands);
        }
        if let Some(details) = details {
            arguments.insert("details".to_string(), Value::String(details));
        }

        self.tool_codex_record_experience(&arguments).await
    }

    pub(super) async fn tool_codex_record_round_summary(
        &self,
        mut arguments: Map<String, Value>,
    ) -> Result<Value> {
        let repo_path = required_str(&arguments, "repo_path")?.to_owned();
        let summary = required_str(&arguments, "summary")?.to_owned();
        if !arguments.contains_key("details") {
            let mut details = vec![format!("summary: {summary}")];
            if let Some(next_steps) = string_array(arguments.get("next_steps")) {
                details.push("next_steps:".to_string());
                details.extend(next_steps.into_iter().map(|step| format!("- {step}")));
            }
            arguments.insert("details".to_string(), Value::String(details.join("\n")));
        }
        arguments.insert(
            "kind".to_string(),
            Value::String("round_summary".to_string()),
        );
        arguments.insert(
            "problem".to_string(),
            Value::String("Coding round handoff summary".to_string()),
        );
        arguments.insert("solution".to_string(), Value::String(summary.clone()));
        arguments.insert("outcome".to_string(), Value::String(summary));

        let mut response = self.tool_codex_record_experience(&arguments).await?;
        if let Some(object) = response.as_object_mut() {
            object.insert("repo_path".to_string(), Value::String(repo_path));
        }
        Ok(response)
    }

    pub(super) async fn tool_codex_search_experience(
        &self,
        arguments: &Map<String, Value>,
    ) -> Result<Value> {
        let query = required_str(arguments, "query")?;
        let limit = positive_usize(arguments, "limit").unwrap_or(CODEX_DEFAULT_LIMIT);
        let repo_path = arguments.get("repo_path").and_then(Value::as_str);
        let language = arguments.get("language").and_then(Value::as_str);
        let kind = arguments.get("kind").and_then(Value::as_str);
        let mut hits = self
            .codex_search_drawers(query, repo_path, language, kind, limit)
            .await?;
        hits.truncate(limit);

        Ok(json!({
            "query": query,
            "repo_path": repo_path,
            "language": language,
            "kind": kind,
            "results": hits.into_iter().map(drawer_to_json).collect::<Vec<_>>(),
        }))
    }

    pub(super) async fn tool_codex_context(&self, arguments: &Map<String, Value>) -> Result<Value> {
        let repo_path = required_str(arguments, "repo_path")?;
        let task = arguments
            .get("task")
            .and_then(Value::as_str)
            .unwrap_or(repo_path);
        let limit = positive_usize(arguments, "limit").unwrap_or(CODEX_DEFAULT_LIMIT);

        let profiles = self
            .db
            .fetch_drawers(Some(CODEX_REPO_WING), Some("repo_profile"), 25)
            .await?
            .into_iter()
            .filter(|drawer| {
                drawer.content.contains(repo_path)
                    || drawer.source_file.as_deref() == Some(repo_path)
            })
            .collect::<Vec<_>>();
        let repo_language = profiles
            .iter()
            .find_map(|drawer| codex_card_scalar(&drawer.content, "language"));

        let incidents = rank_codex_drawers(
            self.db
                .fetch_drawers(
                    Some(CODEX_INCIDENT_WING),
                    None,
                    limit.saturating_mul(4).max(16),
                )
                .await?
                .into_iter()
                .filter(|drawer| drawer.content.contains(repo_path))
                .collect(),
            task,
            repo_path,
            repo_language.as_deref(),
        )
        .into_iter()
        .take(limit)
        .collect::<Vec<_>>();

        let relevant = self
            .codex_search_drawers(task, Some(repo_path), repo_language.as_deref(), None, limit)
            .await?;

        Ok(json!({
            "repo_path": repo_path,
            "task": task,
            "protocol": "Read local AGENTS/INCIDENTS/PROGRESS first; use these MCP records as searchable experience, not as authority over live repo files.",
            "repo_profile": profiles.into_iter().map(drawer_to_json).collect::<Vec<_>>(),
            "recent_incidents": incidents.into_iter().map(drawer_to_json).collect::<Vec<_>>(),
            "relevant_experiences": relevant.into_iter().take(limit).map(drawer_to_json).collect::<Vec<_>>(),
        }))
    }

    async fn codex_search_drawers(
        &self,
        query: &str,
        repo_path: Option<&str>,
        language: Option<&str>,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<Drawer>> {
        let searcher = Searcher::keyword_only(self.db.clone());
        let search_limit = limit.saturating_mul(4).max(16);
        let mut results = Vec::new();

        for wing in [CODEX_EXPERIENCE_WING, CODEX_INCIDENT_WING] {
            let mut drawers = searcher
                .keyword_fallback_search(query, Some(wing), None, search_limit)
                .await?;
            results.append(&mut drawers);
        }

        let mut seen = std::collections::BTreeSet::new();
        results.retain(|drawer| {
            seen.insert(drawer.id.clone())
                && repo_path.is_none_or(|value| {
                    drawer.content.contains(value) || drawer.source_file.as_deref() == Some(value)
                })
                && language
                    .is_none_or(|value| drawer.content.contains(&format!("language: {value}")))
                && kind.is_none_or(|value| drawer.content.contains(&format!("kind: {value}")))
        });

        Ok(rank_codex_drawers(
            results,
            query,
            repo_path.unwrap_or_default(),
            language,
        ))
    }
}
