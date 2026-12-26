#!/usr/bin/env python3
"""Exercise /aimem through Pi RPC without a model or live database."""

import hashlib
import json
import os
from pathlib import Path
import queue
import shutil
import subprocess
import tempfile
import threading

EXTENSION = Path(__file__).with_name("aimem-memory.ts").resolve()


def check(root: Path, pi: str, aimem: str) -> None:
    home = root / "home"
    home.mkdir()
    agent = root / "agent"
    extensions = agent / "extensions"
    extensions.mkdir(parents=True)
    (extensions / EXTENSION.name).symlink_to(EXTENSION)
    db = root / "memory.db"
    env = {"PATH": os.environ["PATH"], "HOME": str(home),
           "AIMEM_BIN": aimem, "AIMEM_DB_PATH": str(db)}
    original, linked, occupied = [root / name for name in ("api", "api-next", "api-other")]
    for repo in (original, linked, occupied):
        subprocess.run(["git", "init", "-q", str(repo)], env=env, check=True)

    def mcp(name, codes_db=None, **arguments):
        request = {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                   "params": {"name": name, "arguments": arguments}}
        flags = ["--codes", "--db-path", str(codes_db)] if codes_db else []
        result = subprocess.run([aimem, "--mcp", "--plain", *flags], env=env, text=True,
                                input=json.dumps(request) + "\n", capture_output=True, check=True, timeout=20)
        return json.loads(json.loads(result.stdout)["result"]["content"][0]["text"])

    def git(*args):
        return subprocess.check_output(["git", "-C", str(original), *args], env=env, text=True).strip()

    def commit(message):
        git("add", "--all")
        git("-c", "user.name=Test", "-c", "user.email=test@example.test", "commit", "-qm", message)
        return git("rev-parse", "HEAD")

    # Seed records using the pre-slash-command Wing and source conventions.
    for i, repo in enumerate((original, occupied), 1):
        wing = "pi_" + hashlib.sha256(str(repo.resolve()).encode()).hexdigest()[:20]
        assert mcp("aimem_add_drawer", wing=wing, room="experience", content=f"Isolated regression card {i}",
                   source_file=str(repo.resolve()), added_by="aimem-pi")["added"] is True

    def run(repo, commands, confirm=False, database=db, pick=None, attached=None, codes_db=None, profile=agent):
        args = [pi, "--offline", "--mode", "rpc", "--no-session", "--no-approve",
                "--agent-dir", str(profile)]
        run_env = dict(env)
        if database is None:
            del run_env["AIMEM_DB_PATH"]
        else:
            run_env["AIMEM_DB_PATH"] = str(database)
        if codes_db:
            run_env["AIMEM_CODES_DB_PATH"] = str(codes_db)
        with subprocess.Popen(args, cwd=repo, env=run_env, text=True, stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE) as proc:
            events = queue.Queue()

            def read_events():
                for line in proc.stdout:
                    events.put(line)
                events.put(None)

            threading.Thread(target=read_events, daemon=True).start()
            messages = []
            try:
                for i, command in enumerate(commands):
                    proc.stdin.write(json.dumps({"id": str(i), "type": "prompt", "message": command}) + "\n")
                    proc.stdin.flush()
                    notice = None
                    while True:
                        line = events.get(timeout=15)
                        assert line is not None, f"Pi exited before handling {command}"
                        event = json.loads(line)
                        assert event["type"] != "agent_start", command
                        if event.get("method") in {"confirm", "select", "editor", "input"}:
                            reply = {"type": "extension_ui_response", "id": event["id"]}
                            if command == "/aimem mode fastforward":
                                assert event["method"] == "confirm", event
                                approved_db = codes_db or (home / ".aimem" / "aimem-codes.db" if database is None else database)
                                assert str(approved_db) in event["message"] and str(repo) in event["message"], event
                                reply["confirmed"] = confirm
                            else:
                                assert command.startswith("/aimem inspect") and pick is not None, event
                                reply.update(pick(event))
                            proc.stdin.write(json.dumps(reply) + "\n")
                            proc.stdin.flush()
                        if event.get("method") == "notify":
                            notice = event
                        if event["type"] == "response" and event["id"] == str(i):
                            assert event["success"] and event["data"]["disposition"] == "handled", event
                            assert notice is not None, command
                            messages.append((notice["notifyType"], notice["message"]))
                            break
                if attached is not None:
                    proc.stdin.write('{"id":"messages","type":"get_messages"}\n')
                    proc.stdin.flush()
                    while True:
                        event = json.loads(events.get(timeout=15))
                        assert event["type"] != "agent_start", event
                        if event.get("id") == "messages":
                            assert event["success"], event
                            attached.extend(event["data"]["messages"])
                            break
            finally:
                proc.stdin.close()
                try:
                    proc.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
                    raise
            return messages

    before, renamed, remote, rejected, relinked, mode = run(original, [
        "/aimem status", "/aimem project set name Example API",
        "/aimem project set remote https://user:synthetic-secret@example.test/api?token=synthetic-secret",
        f"/aimem project set path {occupied}", f"/aimem project set path {linked}", "/aimem mode auto",
    ])
    ((_, after),) = run(linked, ["/aimem status"])
    assert before[0] == "info" and f"Database: {db}" in before[1], before
    assert "Total records: 2" in before[1] and "Current project records: 1" in before[1], before
    uuid = next(line for line in before[1].splitlines() if line.startswith("Project UUID:"))
    assert uuid in after and "Current project records: 1" in after, after
    assert "Project name: Example API" in after and "Remote: https://example.test/api" in after, after
    assert str(linked) in after and "synthetic-secret" not in after, after
    assert renamed[0] == remote[0] == relinked[0] == "info", (renamed, remote, relinked)
    assert rejected[0] == "error" and "No records were merged" in rejected[1], rejected
    assert mode[0] == "warning" and "not available" in mode[1], mode
    settings_path = agent / "aimem-projects.json"
    assert "synthetic-secret" not in settings_path.read_text()

    (original / "app.py").write_text("# Old baseline\n")
    baseline = commit("Existing baseline")
    (cancelled, selected) = run(original, ["/aimem mode fastforward", "/aimem mode"])
    assert "was not enabled" in cancelled[1] and "selected" in selected[1], (cancelled, selected)
    (enabled, empty) = run(original, ["/aimem mode fastforward", "/aimem sync"], confirm=True)
    assert baseline in enabled[1] and "0 new commit" in empty[1], (enabled, empty)
    assert mcp("aimem_status")["total_drawers"] == 2

    (original / "app.py").write_text("# Patch can explain the new behavior\n")
    (original / ".env").write_text("PRIVATE_VALUE=synthetic-sensitive-file\n")
    first = commit("Fastforward fixture: first change\n\nThe body explains the first change.")
    (original / "picture.bin").write_bytes(b"\x00synthetic-binary-data")
    (original / "oversize.txt").write_text("sample text with many lines\n" * 4096)
    second = commit("Fastforward fixture: second change")
    ((kind, error),) = run(original, ["/aimem sync"], database=root / "other.db")
    assert kind == "error" and "not the one approved" in error, (kind, error)
    assert mcp("aimem_status")["total_drawers"] == 2
    (synced, repeated) = run(original, ["/aimem sync", "/aimem sync"])
    assert synced == repeated == ("info", "AiMem: 0 new commit record(s)."), (synced, repeated)
    assert mcp("aimem_status")["total_drawers"] == 4
    wing = "pi_" + hashlib.sha256(str(original).encode()).hexdigest()[:20]
    results = [mcp("aimem_search", query=oid, wing=wing, room="commits")["results"] for oid in (first, second)]
    # A SHA can match another card's parent field. Check the commit ID itself.
    cards = []
    for oid, hits in zip((first, second), results):
        matches = [hit["content"] for hit in hits if f"\nCommit: {oid}\n" in hit["content"]]
        assert len(matches) == 1, (oid, hits)
        cards.extend(matches)
    assert "The body explains the first change." in cards[0], cards[0]
    assert "+# Patch can explain the new behavior" in cards[0], cards[0]
    assert baseline in cards[0] and first in cards[1], cards
    assert all(secret not in "\n".join(cards) for secret in ("synthetic-sensitive-file", "synthetic-binary-data"))
    assert "oversize.txt" in cards[1] and "omitted" in cards[1].lower(), cards[1]

    def choose_inspect(event, approve):
        method = event["method"]
        if method == "input":
            return {"value": "Fastforward fixture first change"}
        if method == "select":
            options = event["options"]
            assert "foreign-inspect-sentinel" not in " ".join(options), options
            selection = next((option for option in options if "first change" in option), None)
            assert selection is not None, options
            return {"value": selection}
        assert method == "confirm", event
        return {"confirmed": approve}

    assert mcp("aimem_add_drawer", wing=wing, room="commits", content="Fastforward fixture first change foreign-inspect-sentinel",
               source_file=str(occupied), added_by="aimem-pi-fastforward")["added"]
    messages, previews = [], []

    def approve_inspect(event):
        if event["method"] == "confirm":
            previews.append(event["message"])
        return choose_inspect(event, True)

    run(original, ["/aimem inspect Fastforward fixture first change"], pick=lambda event: choose_inspect(event, False), attached=messages)
    assert not messages, messages
    run(original, ["/aimem inspect"], pick=approve_inspect, attached=messages)
    assert len(messages) == 1 and messages[0]["role"] == "custom", messages
    assert [messages[0]["content"]] == previews, messages
    text = json.dumps(messages[0], ensure_ascii=False)
    assert first in text and "The body explains the first change." in text, text
    assert "Patch can explain" not in text and "foreign-inspect-sentinel" not in text, text
    assert mcp("aimem_status")["total_drawers"] == 5  # Inspect added only to the conversation.

    settings = json.loads(settings_path.read_text())
    settings[str(original)]["capture"]["head"] = baseline
    settings_path.write_text(json.dumps(settings))
    ((_, _),) = run(original, ["/aimem sync"])
    assert mcp("aimem_status")["total_drawers"] == 5  # Retry after writing but before saving the cursor.
    assert json.loads(settings_path.read_text())[str(original)]["capture"]["head"] == second

    git("reset", "--hard", baseline)
    (original / "app.py").write_text("# Rewritten history\n")
    commit("Rewritten commit must not be archived")
    (paused, disabled) = run(original, ["/aimem sync", "/aimem mode selected"])
    assert paused[0] == "error" and "first-parent history" in paused[1], paused
    assert "selected" in disabled[1], disabled
    (original / "app.py").write_text("# Another change after disabling capture\n")
    commit("A new commit in selected mode")
    ((kind, disabled),) = run(original, ["/aimem sync"])
    assert kind == "error" and "not enabled" in disabled, disabled
    assert mcp("aimem_status")["total_drawers"] == 5

    codes_db = home / ".aimem" / "aimem-codes.db"
    ((kind, portable),) = run(original, ["/aimem status"], database=None)
    assert kind == "info" and f"Database: {codes_db}" in portable, portable
    assert "Database kind: aimem-codes" in portable and "Current project records: 0" in portable, portable
    portable_id = next(line.split(": ", 1)[1] for line in portable.splitlines() if line.startswith("Project UUID:"))
    portable_wing = "pi_" + portable_id.replace("-", "")
    portable_card = "Use portable regression fixture as historical evidence."
    assert mcp("aimem_add_drawer", codes_db=codes_db, wing=portable_wing, room="experience",
               content=portable_card, source_file=f"aimem-project:{portable_id}", added_by="aimem-pi")["added"]

    def transfer(*args):
        return subprocess.check_output([aimem, "codes", *args], env=env, text=True, timeout=20)

    merged = root / "merged.db"
    transfer("merge", "--output", str(merged), str(codes_db), str(codes_db))
    assert transfer("projects", "--input", str(merged)).strip() == f"{portable_id}\t1"
    imported = root / "imported.db"
    transfer("split", "--input", str(merged), "--project", portable_id, "--output", str(imported))
    for exported in (merged, imported):
        assert not Path(f"{exported}-wal").exists()

    # A different checkout and Pi profile on a different machine can explicitly bind the same UUID.
    fresh_agent = root / "other-agent"
    (fresh_agent / "extensions").mkdir(parents=True)
    (fresh_agent / "extensions" / EXTENSION.name).symlink_to(EXTENSION)
    (before, bound, after) = run(linked, ["/aimem status", f"/aimem project bind {portable_id}", "/aimem status"],
                                codes_db=imported, profile=fresh_agent)
    assert "Current project records: 0" in before[1] and portable_id not in before[1], before
    assert bound[0] == after[0] == "info" and portable_id in after[1], (bound, after)
    assert "Current project records: 1" in after[1], after
    scoped = []

    def select_portable(event):
        if event["method"] == "select":
            assert len(event["options"]) == 1, event
            return {"value": event["options"][0]}
        assert event["method"] == "confirm", event
        return {"confirmed": True}

    run(linked, ["/aimem inspect portable regression"], pick=select_portable, attached=scoped,
        codes_db=imported, profile=fresh_agent)
    assert len(scoped) == 1 and portable_card in scoped[0]["content"], scoped
    ((enabled_kind, _),) = run(original, ["/aimem mode fastforward"], database=None, confirm=True)
    assert enabled_kind == "info"
    (original / "app.py").write_text("# Portable patch fixture\n")
    sha = commit("Portable fastforward fixture")
    run(original, ["/aimem sync"], database=None)
    settings = json.loads(settings_path.read_text())
    settings[str(original)]["capture"]["head"] = git("rev-parse", "HEAD^")
    settings_path.write_text(json.dumps(settings))
    ((kind, retry),) = run(original, ["/aimem sync"], database=None)
    assert kind == "info" and "0 new commit record(s)" in retry, retry
    assert json.loads(settings_path.read_text())[str(original)]["capture"]["head"] == sha
    output = mcp("aimem_search", codes_db=codes_db, query=sha, wing=portable_wing, room="commits")
    assert len(output["results"]) == 1 and f"Commit: {sha}" in output["results"][0]["content"], output
    assert mcp("aimem_status")["total_drawers"] == 5  # Legacy database remains separate.


if __name__ == "__main__":
    pi = shutil.which("pi")
    aimem = shutil.which(os.environ.get("AIMEM_BIN") or "aimem")
    assert pi and aimem, "Put pi and aimem on PATH first."
    with tempfile.TemporaryDirectory() as directory:
        check(Path(directory).resolve(), pi, aimem)
    print("Pi RPC: project binding, no-model dispatch, fastforward, inspect, and portable Codes routing passed")
