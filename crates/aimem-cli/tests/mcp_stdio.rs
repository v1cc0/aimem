use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

fn run_mcp(
    db_path: &Path,
    mode_flag: Option<&str>,
    requests: &[Value],
) -> anyhow::Result<Vec<Value>> {
    let mut server = Command::new(env!("CARGO_BIN_EXE_aimem"))
        .args(["--mcp", "--db-path"])
        .arg(db_path)
        .args(mode_flag)
        .env("HOME", db_path.parent().unwrap())
        .env("HF_HUB_CACHE", db_path.with_extension("hf-cache"))
        .env("HF_ENDPOINT", "not-a-url")
        .env("RUST_LOG", "debug")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let mut stdin = server.stdin.take().expect("piped stdin");
    for request in requests {
        writeln!(stdin, "{request}")?;
    }
    drop(stdin);

    let output = server.wait_with_output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(std::str::from_utf8(&output.stdout)?
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?)
}

fn tool_call(id: u64, name: &str, arguments: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": arguments}})
}

fn tool_payload(response: &Value) -> anyhow::Result<Value> {
    let payload = response["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("expected tool result, got {response}"));
    Ok(serde_json::from_str(payload)?)
}

#[test]
fn mcp_defaults_to_plain_and_uses_the_cli_database_over_stdio() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let db_path = temp.path().join("aimem.db");
    let responses = run_mcp(
        &db_path,
        None,
        &[
            json!({"jsonrpc":"2.0","id":1,"method":"initialize"}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            tool_call(
                3,
                "code_record_experience",
                json!({
                    "repo_path": "./test-repo", "kind": "testing",
                    "problem": "Check MCP startup.", "solution": "Start aimem with --mcp."
                }),
            ),
            tool_call(4, "aimem_status", json!({})),
            tool_call(5, "aimem_search", json!({ "query": "zzzzzz" })),
        ],
    )?;

    assert_eq!(responses.len(), 5);
    assert_eq!(responses[0]["id"], 1);
    assert_eq!(responses[0]["result"]["serverInfo"]["name"], "aimem");
    let tools = responses[1]["result"]["tools"]
        .as_array()
        .expect("tools array");
    assert!(
        tools
            .iter()
            .any(|tool| tool["name"] == "code_record_experience")
    );
    let recorded = tool_payload(&responses[2])?;
    assert_eq!(recorded["recorded"], true);
    assert_eq!(tool_payload(&responses[3])?["mode"], "plain");
    let miss = tool_payload(&responses[4])?;
    assert_eq!(miss["strategy"], "none");
    assert_eq!(miss["results"], json!([]));
    assert!(miss.get("semantic_error").is_none());

    let output = Command::new(env!("CARGO_BIN_EXE_aimem"))
        .arg("--db-path")
        .arg(&db_path)
        .arg("status")
        .env("HOME", temp.path())
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(std::str::from_utf8(&output.stdout)?.contains("drawers: 1"));

    for (flag, mode) in [("--plain", "plain")]
        .into_iter()
        .chain(cfg!(feature = "rag").then_some(("--rag", "rag")))
    {
        let responses = run_mcp(
            &db_path,
            Some(flag),
            &[
                tool_call(1, "aimem_status", json!({})),
                tool_call(2, "aimem_search", json!({ "query": "zzzzzz" })),
                tool_call(3, "aimem_search", json!({ "query": "startup" })),
            ],
        )?;
        let status = tool_payload(&responses[0])?;
        assert_eq!(status["mode"], mode);
        assert_eq!(status["total_drawers"], 1);
        let hit = tool_payload(&responses[2])?;
        assert_eq!(hit["strategy"], "keyword");
        assert_eq!(hit["results"][0]["id"], recorded["drawer"]["id"]);
        assert!(hit.get("semantic_error").is_none());
        let miss = tool_payload(&responses[1])?;
        assert_eq!(miss["strategy"], "none");
        assert_eq!(miss["results"], json!([]));
        if flag == "--rag" {
            assert_eq!(
                miss["semantic_error"],
                "failed to load local embedding model"
            );
        } else {
            assert!(miss.get("semantic_error").is_none());
        }
    }

    Ok(())
}

#[test]
fn mcp_mode_flags_conflict_and_require_mcp_even_with_subcommands() -> anyhow::Result<()> {
    for (args, error) in [
        (&["--mcp", "--plain", "--rag"][..], "cannot be used with"),
        (&["--plain"][..], "required arguments were not provided"),
        (&["--rag"][..], "required arguments were not provided"),
        (&["--plain", "status"][..], "--plain requires --mcp"),
        (&["--rag", "status"][..], "--rag requires --mcp"),
        (&["status", "--plain"][..], "unexpected argument '--plain'"),
        (&["status", "--rag"][..], "unexpected argument '--rag'"),
        (
            &["--mcp", "status"][..],
            "--mcp cannot be combined with a subcommand",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_aimem"))
            .args(args)
            .output()?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {stderr}");
        assert!(stderr.contains(error), "{args:?}: {stderr}");
    }
    Ok(())
}

#[cfg(not(feature = "rag"))]
#[test]
fn rag_request_fails_before_creating_database_without_feature() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let db_path = temp.path().join("not-created.db");
    let output = Command::new(env!("CARGO_BIN_EXE_aimem"))
        .args(["--mcp", "--rag", "--db-path"])
        .arg(&db_path)
        .env("HOME", temp.path())
        .output()?;
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--features rag"), "{stderr}");
    assert!(!db_path.exists());
    Ok(())
}

#[cfg(not(feature = "rag"))]
#[test]
fn plain_cli_mines_and_finds_text_without_a_model() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    std::fs::create_dir(&input)?;
    std::fs::write(input.join("aimem.yaml"), "wing: test\n")?;
    let note = "Plain mode searchable note with enough text to form a project drawer.";
    std::fs::write(input.join("note.md"), note)?;
    for flag in [None, Some("--no-embed")] {
        let db = temp.path().join(if flag.is_some() {
            "flag.db"
        } else {
            "default.db"
        });
        let cli = || {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_aimem"));
            cmd.env("HOME", temp.path())
                .env("GEMINI_API_KEY", "unrelated-test-key")
                .arg("--db-path")
                .arg(&db);
            cmd
        };
        let mine = cli().arg("mine").arg(&input).args(flag).output()?;
        assert!(
            mine.status.success(),
            "{}",
            String::from_utf8_lossy(&mine.stderr)
        );
        let search = cli().args(["search", "searchable"]).output()?;
        assert!(
            search.status.success(),
            "{}",
            String::from_utf8_lossy(&search.stderr)
        );
        assert!(String::from_utf8(search.stdout)?.contains(note));
    }
    Ok(())
}

#[cfg(not(feature = "rag"))]
#[test]
fn explicit_gemini_keys_are_not_ignored_without_rag() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let db = temp.path().join("unused.db");
    for args in [
        vec!["mine", ".", "--gemini-key", "test-key"],
        vec!["search", "query", "--gemini-key", "test-key"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_aimem"))
            .arg("--db-path")
            .arg(&db)
            .env("HOME", temp.path())
            .args(args)
            .output()?;
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("--features rag"));
        assert!(!db.exists());
    }
    Ok(())
}

#[test]
fn status_reports_identity_presence_and_token_estimate() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let db_path = temp.path().join("aimem.db");
    let identity_path = temp.path().join("identity.txt");
    let status = || -> anyhow::Result<String> {
        let output = Command::new(env!("CARGO_BIN_EXE_aimem"))
            .arg("--db-path")
            .arg(&db_path)
            .arg("status")
            .env("HOME", temp.path())
            .env("AIMEM_IDENTITY_PATH", &identity_path)
            .output()?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8(output.stdout)?)
    };

    assert!(status()?.contains("(missing, ~0 tokens)"));
    std::fs::write(&identity_path, "12345678")?;
    assert!(status()?.contains("(present, ~2 tokens)"));
    std::fs::write(&identity_path, [0xff])?;
    assert!(status()?.contains("(present, ~0 tokens)"));
    Ok(())
}
