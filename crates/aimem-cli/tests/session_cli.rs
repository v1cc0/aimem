use std::{
    io::Write,
    path::Path,
    process::{Child, Command, Output, Stdio},
};

use serde_json::{Value, json};

const PROJECT: &str = "11111111-1111-4111-8111-111111111111";
const OTHER: &str = "22222222-2222-4222-8222-222222222222";

fn private_dir() -> std::io::Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder.tempdir()
}

fn cli(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_aimem"));
    command.env_clear().env("HOME", home);
    command
}

fn codes(path: &Path) -> Command {
    let mut command = cli(path.parent().unwrap());
    command.args(["--codes", "--db-path"]).arg(path);
    command
}

fn seed(path: &Path) {
    let result = codes(path).arg("status").output().unwrap();
    assert!(result.status.success(), "{result:?}");
}

fn bridge(path: &Path, project: &str) -> Command {
    let mut command = codes(path);
    command.args(["session", "--project", project]);
    command
}

fn start(command: &mut Command, raw: &[u8]) -> Child {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(raw).unwrap();
    child
}

fn parse(output: Output, error: Option<&str>) -> Value {
    assert_eq!(
        output.status.code(),
        Some(i32::from(error.is_some())),
        "{output:?}"
    );
    assert!(output.stderr.is_empty(), "{output:?}");
    assert_eq!(output.stdout.iter().filter(|&&b| b == b'\n').count(), 1);
    let result = serde_json::from_slice(&output.stdout).unwrap();
    if let Some(code) = error {
        assert_eq!(result, json!({"error":code}));
    }
    result
}

fn rpc(path: &Path, project: &str, request: Value, error: Option<&str>) -> Value {
    let raw = serde_json::to_vec(&request).unwrap();
    parse(
        start(&mut bridge(path, project), &raw)
            .wait_with_output()
            .unwrap(),
        error,
    )
}

fn item(id: &str, session: &str, time: i64) -> Value {
    json!({"id":id,"session":session,"time":time,"role":"assistant","text":"archivedsyntheticneedle"})
}

fn put(items: Vec<Value>) -> Value {
    json!({"op":"put","items":items})
}

fn mcp(path: &Path, name: &str, arguments: Value) -> Value {
    let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}});
    let output = start(codes(path).arg("--mcp"), format!("{request}\n").as_bytes())
        .wait_with_output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[test]
fn session_cli_pages_edits_and_recalls_only_archived_copies() -> anyhow::Result<()> {
    let temp = private_dir()?;
    let db = temp.path().join("codes.db");
    seed(&db);
    let row = mcp(
        &db,
        "aimem_add_drawer",
        json!({
            "wing":format!("pi_{}", PROJECT.replace('-', "")),
            "room":"experience","source_file":format!("aimem-project:{PROJECT}"),"content":"independentdrawerneedle"
        }),
    );
    assert_eq!(row["added"], true);
    let call = |request| rpc(&db, PROJECT, request, None);
    assert_eq!(call(json!({"op":"list"})), json!({"items":[],"next":null}));
    let a = item("a", "source-one", 11);
    let b = item("b", "source-two", 11);
    let c = item("c", "source-two", 13);
    assert_eq!(
        call(put(vec![c.clone(), b.clone(), a.clone()])),
        json!({"added":3})
    );
    assert_eq!(
        rpc(&db, OTHER, json!({"op":"list"}), None),
        json!({"items":[],"next":null})
    );
    assert_eq!(
        rpc(&db, OTHER, put(vec![item("a", "other-source", 20)]), None),
        json!({"added":1})
    );
    assert_eq!(
        call(json!({"op":"get","id":"a"}))["item"]["session"],
        "source-one"
    );

    let first = call(json!({"op":"list","limit":1}));
    assert_eq!(
        first,
        json!({"items":[{"id":"a","session":"source-one","time":11,"role":"assistant","title":null,"note":null}],"next":{"time":11,"id":"a"}})
    );
    let second = call(json!({"op":"list","after":first["next"],"session":"source-two","limit":2}));
    assert_eq!(second["items"][0]["id"], "b");
    assert_eq!(second["items"][1]["id"], "c");
    assert_eq!(second["next"], Value::Null);
    assert_eq!(
        call(json!({"op":"list","session":"source-one"}))["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let edit = json!({"op":"edit","id":"a","title":"Local title","note":"note 'quoted'"});
    assert_eq!(call(edit.clone()), json!({"changed":true}));
    assert_eq!(call(edit), json!({"changed":false}));
    let mut replay = a.clone();
    replay["title"] = json!("do not replace local title");
    assert_eq!(call(put(vec![replay])), json!({"added":0}));
    let archived = call(json!({"op":"get","id":"a"}));
    assert_eq!(archived["item"]["title"], "Local title");
    assert_eq!(archived["item"]["note"], "note 'quoted'");
    assert_eq!(archived["item"]["text"], a["text"]);
    assert_eq!(
        call(json!({"op":"edit","id":"a","title":null,"note":null})),
        json!({"changed":true})
    );
    assert_eq!(
        call(json!({"op":"get","id":"a"}))["item"]["note"],
        Value::Null
    );

    let recall = |query| mcp(&db, "aimem_search", json!({"query":query}));
    let hit = recall("independentdrawerneedle");
    assert_eq!(hit["results"][0]["content"], "independentdrawerneedle");
    assert!(
        !recall("archivedsyntheticneedle")["results"]
            .to_string()
            .contains("archivedsyntheticneedle")
    );
    let delete = json!({"op":"delete","id":"b"});
    assert_eq!(call(delete.clone()), json!({"changed":true}));
    assert_eq!(call(delete), json!({"changed":false}));
    assert_eq!(call(json!({"op":"get","id":"b"})), json!({"item":null}));
    assert_eq!(call(put(vec![b.clone()])), json!({"added":0}));

    // A stopped-writer backup carries its WAL too; the transient shared-memory file is not data.
    let backup = temp.path().join("backup.db");
    std::fs::copy(&db, &backup)?;
    let wal = db.with_file_name("codes.db-wal");
    if wal.is_file() {
        std::fs::copy(wal, backup.with_file_name("backup.db-wal"))?;
    }
    assert_eq!(
        rpc(&backup, PROJECT, json!({"op":"get","id":"a"}), None)["item"]["text"],
        a["text"]
    );
    assert_eq!(
        rpc(&backup, PROJECT, put(vec![b]), None),
        json!({"added":0})
    );
    Ok(())
}

#[test]
fn session_cli_gates_automatic_put_by_current_epoch_and_tombstones() -> anyhow::Result<()> {
    let temp = private_dir()?;
    let db = temp.path().join("codes.db");
    seed(&db);
    let call = |request| rpc(&db, PROJECT, request, None);
    let status = json!({"op":"status"});
    let on = json!({"op":"toggle","enabled":true});
    let off = json!({"op":"toggle","enabled":false});
    let disabled = json!({"enabled":false,"since":null});
    assert_eq!(call(status.clone()), disabled);
    assert_eq!(call(off.clone()), disabled);
    assert_eq!(call(json!({"op":"occupied"})), json!({"occupied":false}));
    let auto = |since, items| json!({"op":"put","since":since,"items":items});
    rpc(
        &db,
        PROJECT,
        auto(1, vec![item("pre", "s", 2)]),
        Some("sync_epoch_changed"),
    );
    let enabled = call(on.clone());
    let since = enabled["since"].as_i64().unwrap();
    assert!(since > 0);
    assert_eq!(call(on.clone()), enabled);
    assert_eq!(call(status.clone()), enabled);
    let future = item("future", "s", since + 1);
    assert_eq!(
        call(auto(
            since,
            vec![
                item("past", "s", since - 1),
                item("edge", "s", since),
                future.clone()
            ]
        )),
        json!({"added":1})
    );
    assert_eq!(
        call(json!({"op":"delete","id":"future"})),
        json!({"changed":true})
    );
    assert_eq!(call(auto(since, vec![future])), json!({"added":0}));
    assert_eq!(call(off), disabled);
    rpc(
        &db,
        PROJECT,
        auto(since, vec![item("disabled", "s", since + 1)]),
        Some("sync_epoch_changed"),
    );
    assert_eq!(
        call(put(vec![item("explicit", "s", 1)])),
        json!({"added":1})
    );
    assert!(call(on)["since"].as_i64().unwrap() > since);
    rpc(
        &db,
        PROJECT,
        auto(since, vec![item("stale", "s", since + 100)]),
        Some("sync_epoch_changed"),
    );
    assert_eq!(
        call(json!({"op":"list"}))["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    Ok(())
}

#[test]
fn session_cli_rejects_malformed_or_conflicting_batches_without_partial_writes()
-> anyhow::Result<()> {
    let temp = private_dir()?;
    let db = temp.path().join("codes.db");
    let status = json!({"op":"status"});
    rpc(
        &db,
        PROJECT,
        status.clone(),
        Some("codes_database_required"),
    );
    assert!(!db.exists());
    let general = temp.path().join("general.db");
    assert!(
        cli(temp.path())
            .arg("--db-path")
            .arg(&general)
            .arg("status")
            .output()?
            .status
            .success()
    );
    rpc(
        &general,
        PROJECT,
        status.clone(),
        Some("codes_database_required"),
    );
    assert!(
        cli(temp.path())
            .arg("--db-path")
            .arg(&general)
            .arg("status")
            .output()?
            .status
            .success()
    );
    seed(&db);
    rpc(&db, "Not-UUID", status.clone(), Some("invalid_project"));
    for mut command in [
        {
            let mut cmd = cli(temp.path());
            cmd.arg("--db-path").arg(&db);
            cmd
        },
        {
            let mut cmd = cli(temp.path());
            cmd.arg("--codes").env("AIMEM_CODES_DB_PATH", &db);
            cmd
        },
    ] {
        parse(
            command.args(["session", "--project", PROJECT]).output()?,
            Some("codes_database_required"),
        );
    }

    let valid = item("good", "s", 1);
    for (field, value) in [
        ("id", json!("' OR 1=1 --")),
        ("session", json!("é")),
        ("id", json!("a".repeat(129))),
        ("time", json!(0)),
        ("time", json!(9_007_199_254_740_992_i64)),
        ("role", json!("tool")),
        ("text", json!("é".repeat(16385))),
        ("title", json!("é".repeat(129))),
        ("note", json!("x".repeat(4097))),
    ] {
        let mut bad = valid.clone();
        bad[field] = value;
        rpc(
            &db,
            PROJECT,
            put(vec![valid.clone(), bad]),
            Some("invalid_request"),
        );
    }
    for bad in [
        json!(["status"]),
        json!({"op":"list","after":[1,"good"]}),
        json!({"op":"put","items":[["good","s",1,"user","synthetic",null,null]]}),
        json!({"op":"status","text":"DO_NOT_ECHO"}),
        json!({"op":"unknown"}),
        json!({"op":"put","items":[],"since":null}),
        json!({"op":"list","limit":101}),
        json!({"op":"list","after":{"time":0,"id":"good"}}),
        json!({"op":"edit","id":"good","title":null}),
        put(vec![valid.clone(); 201]),
    ] {
        rpc(&db, PROJECT, bad, Some("invalid_request"));
    }
    for bad in [
        &b"{\"op\":\"status\"}\n{\"op\":\"occupied\"}"[..],
        b"{\"op\":\"status\",\"op\":\"occupied\"}",
        b"{\"op\":\"put\",\"items\":\"DO_NOT_ECHO",
        b"\xff",
        &vec![b' '; 8 * 1024 * 1024 + 1],
    ] {
        parse(
            start(&mut bridge(&db, PROJECT), bad).wait_with_output()?,
            Some("invalid_request"),
        );
    }
    let mut conflict = valid.clone();
    conflict["text"] = json!("DO_NOT_ECHO");
    rpc(
        &db,
        PROJECT,
        put(vec![valid.clone(), conflict.clone()]),
        Some("conflicting_item"),
    );
    assert_eq!(
        rpc(&db, PROJECT, json!({"op":"get","id":"good"}), None),
        json!({"item":null})
    );
    assert_eq!(
        rpc(&db, PROJECT, put(vec![valid]), None),
        json!({"added":1})
    );
    rpc(
        &db,
        PROJECT,
        put(vec![item("earlier", "s", 1), conflict]),
        Some("conflicting_item"),
    );
    assert_eq!(
        rpc(&db, PROJECT, json!({"op":"get","id":"earlier"}), None),
        json!({"item":null})
    );
    Ok(())
}

#[test]
fn codes_transfer_refuses_to_omit_session_tombstones_or_state_but_can_split_another_project()
-> anyhow::Result<()> {
    let temp = private_dir()?;
    let db = temp.path().join("codes.db");
    seed(&db);
    for project in [PROJECT, OTHER] {
        assert_eq!(
            mcp(
                &db,
                "aimem_add_drawer",
                json!({
                    "wing":format!("pi_{}", project.replace('-', "")),
                    "room":"experience","source_file":format!("aimem-project:{project}"),"content":"drawer"
                })
            )["added"],
            true
        );
    }
    let merge = temp.path().join("merge.db");
    let split = temp.path().join("split.db");
    let reject_transfer = || {
        for output in [
            cli(temp.path())
                .args(["codes", "merge", "--output"])
                .arg(&merge)
                .arg(&db)
                .output()
                .unwrap(),
            cli(temp.path())
                .args(["codes", "split", "--project", PROJECT, "--input"])
                .arg(&db)
                .arg("--output")
                .arg(&split)
                .output()
                .unwrap(),
        ] {
            assert!(!output.status.success(), "{output:?}");
            assert!(
                String::from_utf8_lossy(&output.stderr).contains("transfer would omit session"),
                "{output:?}"
            );
        }
        assert!(!merge.exists() && !split.exists());
    };
    rpc(&db, PROJECT, put(vec![item("gone", "s", 1)]), None);
    reject_transfer();
    rpc(&db, PROJECT, json!({"op":"delete","id":"gone"}), None);
    assert_eq!(
        rpc(&db, PROJECT, json!({"op":"occupied"}), None),
        json!({"occupied":true})
    );
    reject_transfer();
    let result = cli(temp.path())
        .args(["codes", "split", "--project", OTHER, "--input"])
        .arg(&db)
        .arg("--output")
        .arg(&split)
        .output()?;
    assert!(result.status.success(), "{result:?}");
    rpc(&split, OTHER, json!({"op":"toggle","enabled":true}), None);
    rpc(&split, OTHER, json!({"op":"toggle","enabled":false}), None);
    assert_eq!(
        rpc(&split, OTHER, json!({"op":"occupied"}), None),
        json!({"occupied":true})
    );
    let result = cli(temp.path())
        .args(["codes", "merge", "--output"])
        .arg(&merge)
        .arg(&split)
        .output()?;
    assert!(!result.status.success() && !merge.exists(), "{result:?}");
    assert!(String::from_utf8_lossy(&result.stderr).contains("transfer would omit session"));
    Ok(())
}

#[test]
fn session_cli_serializes_concurrent_writers() -> anyhow::Result<()> {
    let temp = private_dir()?;
    let db = temp.path().join("codes.db");
    seed(&db);
    let mut first = bridge(&db, PROJECT)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut second = bridge(&db, PROJECT)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let request = put(vec![item("one", "s", 1)]).to_string();
    first.stdin.take().unwrap().write_all(request.as_bytes())?;
    second.stdin.take().unwrap().write_all(request.as_bytes())?;
    let results = [
        parse(first.wait_with_output()?, None),
        parse(second.wait_with_output()?, None),
    ];
    assert_eq!(
        results
            .iter()
            .map(|v| v["added"].as_u64().unwrap())
            .sum::<u64>(),
        1
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn session_cli_requires_owner_only_database_and_directory_for_writes() -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let temp = private_dir()?;
    let db = temp.path().join("codes.db");
    seed(&db);
    let on = json!({"op":"toggle","enabled":true});
    std::fs::set_permissions(temp.path(), std::fs::Permissions::from_mode(0o755))?;
    rpc(
        &db,
        PROJECT,
        on.clone(),
        Some("unsafe_database_permissions"),
    );
    assert_eq!(
        std::fs::metadata(temp.path())?.permissions().mode() & 0o777,
        0o755
    );
    std::fs::set_permissions(temp.path(), std::fs::Permissions::from_mode(0o700))?;
    std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o640))?;
    rpc(
        &db,
        PROJECT,
        on.clone(),
        Some("unsafe_database_permissions"),
    );
    assert_eq!(
        rpc(&db, PROJECT, json!({"op":"status"}), None),
        json!({"enabled":false,"since":null})
    );
    assert_eq!(std::fs::metadata(&db)?.permissions().mode() & 0o777, 0o640);
    std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o600))?;
    assert_eq!(rpc(&db, PROJECT, on, None)["enabled"], true);
    Ok(())
}
