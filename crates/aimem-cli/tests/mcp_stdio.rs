use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

#[test]
fn mcp_uses_the_cli_database_and_keeps_stdout_for_json_rpc() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let db_path = temp.path().join("aimem.db");
    let mut server = Command::new(env!("CARGO_BIN_EXE_aimem"))
        .args(["--mcp", "--db-path"])
        .arg(&db_path)
        .env("RUST_LOG", "debug")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let mut stdin = server.stdin.take().expect("piped stdin");
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc":"2.0","id":1,"method":"initialize"})
    )?;
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc":"2.0","method":"notifications/initialized"})
    )?;
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})
    )?;
    writeln!(
        stdin,
        "{}",
        json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {
                "name": "codex_record_experience",
                "arguments": {
                    "repo_path": "./test-repo", "kind": "testing",
                    "problem": "Check MCP startup.", "solution": "Start aimem with --mcp."
                }
            }
        })
    )?;
    drop(stdin);

    let output = server.wait_with_output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let responses = std::str::from_utf8(&output.stdout)?
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(responses.len(), 3);
    assert_eq!(responses[0]["id"], 1);
    assert_eq!(responses[0]["result"]["serverInfo"]["name"], "aimem");
    let tools = responses[1]["result"]["tools"]
        .as_array()
        .expect("tools array");
    assert!(
        tools
            .iter()
            .any(|tool| tool["name"] == "codex_record_experience")
    );
    let payload = responses[2]["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("expected tool result, got {}", responses[2]));
    let recorded: Value = serde_json::from_str(payload)?;
    assert_eq!(recorded["recorded"], true);

    let output = Command::new(env!("CARGO_BIN_EXE_aimem"))
        .arg("--db-path")
        .arg(&db_path)
        .arg("status")
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(std::str::from_utf8(&output.stdout)?.contains("drawers: 1"));

    Ok(())
}
