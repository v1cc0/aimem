#!/usr/bin/env python3
"""Exercise /aimem through Pi RPC with isolated databases and a scripted model endpoint."""

import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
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
    revoke_prompt = "Stop AiMem before a pending save call"
    save_prompt = "Exercise bounded AiMem lesson saves"
    headless_prompt = "Exercise AiMem without an interactive UI"
    privacy_prompt = "Exercise the AiMem sensitive text boundaries"
    revoke_waiting = threading.Event()
    revoke_release = threading.Event()
    fake_token = "ghp_fixtureOnly1234567890"
    home = root / "home"
    home.mkdir()
    agent = root / "agent"
    extensions = agent / "extensions"
    extensions.mkdir(parents=True)
    (extensions / EXTENSION.name).symlink_to(EXTENSION)
    db = root / "memory.db"
    env = {"PATH": os.environ["PATH"], "HOME": str(home),
           "AIMEM_BIN": aimem, "AIMEM_DB_PATH": str(db)}
    original, linked, occupied, path_fresh = [root / name for name in ("api", "api-next", "api-other", "api-link")]
    for repo in (original, linked, occupied, path_fresh):
        subprocess.run(["git", "init", "-q", str(repo)], env=env, check=True)

    def mcp(name, codes_db=None, database=db, **arguments):
        request = {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                   "params": {"name": name, "arguments": arguments}}
        flags = ["--codes", "--db-path", str(codes_db)] if codes_db else []
        result = subprocess.run([aimem, "--mcp", "--plain", *flags], env={**env, "AIMEM_DB_PATH": str(database)}, text=True,
                                input=json.dumps(request) + "\n", capture_output=True, check=True, timeout=20)
        return json.loads(json.loads(result.stdout)["result"]["content"][0]["text"])

    def git(*args, repo=original):
        return subprocess.check_output(["git", "-C", str(repo), *args], env=env, text=True).strip()

    def commit(message, repo=original):
        git("add", "--all", repo=repo)
        git("-c", "user.name=Test", "-c", "user.email=test@example.test", "commit", "-qm", message, repo=repo)
        return git("rev-parse", "HEAD", repo=repo)

    # Seed records using the pre-slash-command Wing and source conventions.
    for i, repo in enumerate((original, occupied), 1):
        wing = "pi_" + hashlib.sha256(str(repo.resolve()).encode()).hexdigest()[:20]
        assert mcp("aimem_add_drawer", wing=wing, room="experience", content=f"Isolated regression card {i}",
                   source_file=str(repo.resolve()), added_by="aimem-pi")["added"] is True

    def run(repo, commands, database=db, pick=None, attached=None, codes_db=None, profile=agent,
            model=None, privacy_classifier=None):
        args = [pi, "--offline", "--mode", "rpc", "--no-session", "--no-approve",
                "--agent-dir", str(profile)]
        if model:
            args += ["--model", model]
        run_env = dict(env)
        if privacy_classifier:
            run_env["AIMEM_PRIVACY_CLASSIFIER"] = privacy_classifier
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
                    kind = "new_session" if command is None else "prompt"
                    slash = command is not None and command.startswith("/")
                    proc.stdin.write(json.dumps({"id": str(i), "type": kind, "message": command}) + "\n")
                    proc.stdin.flush()
                    if command == revoke_prompt:
                        assert revoke_waiting.wait(timeout=10), "Model did not wait before proposing the save"
                        proc.stdin.write(json.dumps({"id": "revoke", "type": "prompt", "message": "/aimem off"}) + "\n")
                        proc.stdin.flush()
                    notice = None
                    settled = response = False
                    while True:
                        line = events.get(timeout=15)
                        assert line is not None, f"Pi exited before handling {command}"
                        event = json.loads(line)
                        if slash or command is None:
                            assert event["type"] != "agent_start", command
                        if event.get("method") in {"confirm", "select", "editor", "input"}:
                            reply = {"type": "extension_ui_response", "id": event["id"]}
                            assert slash and command.startswith("/aimem inspect") and pick is not None, event
                            reply.update(pick(event))
                            proc.stdin.write(json.dumps(reply) + "\n")
                            proc.stdin.flush()
                        if event.get("method") == "notify":
                            notice = event
                        if event["type"] == "response" and event["id"] == "revoke":
                            assert event["success"] and event["data"]["disposition"] == "handled", event
                            assert notice and notice["message"] == "AiMem mode: off", notice
                            revoke_release.set()
                        if event["type"] == "response" and event["id"] == str(i):
                            assert event["success"], event
                            if slash:
                                assert event["data"]["disposition"] == "handled" and notice is not None, event
                                messages.append((notice["notifyType"], notice["message"]))
                                break
                            if command is None:
                                assert not event["data"]["cancelled"], event
                                break
                            response = True
                        if event["type"] == "agent_settled":
                            settled = True
                        if response and settled:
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

    before, renamed, remote, rejected, relinked = run(original, [
        "/aimem status", "/aimem project set name Example API",
        "/aimem project set remote https://user:synthetic-secret@example.test/api?token=synthetic-secret",
        f"/aimem project set path {occupied}", f"/aimem project set path {linked}",
    ])
    ((_, after),) = run(linked, ["/aimem status"])
    assert before[0] == "info" and f"Database: {db}" in before[1], before
    assert "AiMem mode: on" in before[1] and "Git archive: on by default (not initialized)" in before[1], before
    assert "Total records: 2" in before[1] and "Current project records: 1" in before[1], before
    uuid = next(line for line in before[1].splitlines() if line.startswith("Project UUID:"))
    assert uuid in after and "Current project records: 1" in after, after
    assert "Project name: Example API" in after and "Remote: https://example.test/api" in after, after
    assert str(linked) in after and "synthetic-secret" not in after, after
    assert renamed[0] == remote[0] == relinked[0] == "info", (renamed, remote, relinked)
    assert rejected[0] == "error" and "No records were merged" in rejected[1], rejected
    settings_path = agent / "aimem-projects.json"
    assert "synthetic-secret" not in settings_path.read_text()
    before_removed = settings_path.read_bytes()
    before_removed_records = mcp("aimem_status")["total_drawers"]
    mode, tool_recall, capture, sync = run(original, ["/aimem mode auto", "/aimem tool-recall off", "/aimem capture", "/aimem sync"])
    assert mode[0] == tool_recall[0] == capture[0] == sync[0] == "warning", (mode, tool_recall, capture, sync)
    assert all("/aimem mode" not in message and "/aimem tool-recall" not in message and
               "/aimem capture" not in message and "/aimem sync" not in message
               for _, message in (mode, tool_recall, capture, sync)), (mode, tool_recall, capture, sync)
    assert settings_path.read_bytes() == before_removed and mcp("aimem_status")["total_drawers"] == before_removed_records

    (original / "app.py").write_text("# Old baseline\n")
    baseline = commit("Existing baseline")
    ((_, enabled),) = run(original, ["/aimem status"])
    assert baseline in enabled and "Git archive: on" in enabled, enabled
    path_change, path_restore = run(original, [f"/aimem project set path {path_fresh}", f"/aimem project set path {linked}"])
    assert path_change[0] == path_restore[0] == "info", (path_change, path_restore)
    assert json.loads(settings_path.read_text())[str(original)]["capture"]["root"] == str(original)
    ((_, removed_sync),) = run(original, ["/aimem sync"])
    assert removed_sync.startswith("Usage: /aimem status") and baseline in json.loads(settings_path.read_text())[str(original)]["capture"]["head"], removed_sync
    assert mcp("aimem_status")["total_drawers"] == 2
    # Model the format of a legacy, explicitly enabled archive before testing resume and retries.
    settings = json.loads(settings_path.read_text())
    del settings[str(original)]["capture"]["automatic"]
    settings_path.write_text(json.dumps(settings))

    (original / "app.py").write_text("# Patch can explain the new behavior\n")
    (original / ".env").write_text("PRIVATE_VALUE=synthetic-sensitive-file\n")
    first = commit("Fastforward fixture: first change\n\nThe body explains the first change.")
    # The global switch preserves the existing pre-switch approval and cursor.
    # Seed the off marker via the command in an unapproved checkout before restarting in the approved one.
    (legacy_on, legacy_off, off) = run(linked, ["/aimem mode fastforward", "/aimem mode selected", "/aimem off"])
    assert legacy_on[0] == legacy_off[0] == "warning", (legacy_on, legacy_off)
    assert all("/aimem capture" not in message and "/aimem mode" not in message for _, message in (legacy_on, legacy_off)), (legacy_on, legacy_off)
    assert off == ("info", "AiMem mode: off"), off
    before_off = settings_path.read_bytes()
    assert json.loads(before_off)[str(original)]["capture"]["head"] == baseline
    blocked = run(original, ["/aimem mode", "/aimem status", "/aimem inspect fixture", "/aimem sync",
                             "/aimem capture off", "/aimem project set name Blocked"], database=root / "off.db")
    assert blocked[0][0] == "error" and blocked[1] == off, blocked
    assert all(kind == "error" and "/aimem on" in text for kind, text in blocked[2:]), blocked
    assert settings_path.read_bytes() == before_off and not (root / "off.db").exists()
    assert mcp("aimem_status")["total_drawers"] == 2
    on, status = run(original, ["/aimem on", "/aimem status"])
    assert on == ("info", "AiMem mode: on") and first in status[1], (on, status)
    (original / "picture.bin").write_bytes(b"\x00synthetic-binary-data")
    (original / "oversize.txt").write_text("sample text with many lines\n" * 4096)
    second = commit(f"Fastforward fixture: second change\n\nAuthorization: Bearer {fake_token}")
    ((_, wrong_database),) = run(original, ["/aimem status"], database=root / "other.db")
    assert "Captured through:" in wrong_database and json.loads(settings_path.read_text())[str(original)]["capture"]["head"] == first
    assert mcp("aimem_status")["total_drawers"] == 3
    (synced, repeated) = run(original, ["/aimem status", "/aimem status"])
    assert "Captured through:" in synced[1] and "Captured through:" in repeated[1], (synced, repeated)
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
    assert fake_token not in cards[1] and "[Message omitted: possible secret]" in cards[1], cards[1]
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
    ((_, _),) = run(original, ["/aimem status"])
    assert mcp("aimem_status")["total_drawers"] == 5  # Retry after writing but before saving the cursor.
    assert json.loads(settings_path.read_text())[str(original)]["capture"]["head"] == second

    git("reset", "--hard", baseline)
    (original / "app.py").write_text("# Rewritten history\n")
    commit("Rewritten commit must not be archived")
    paused, disabled = run(original, ["/aimem status", "/aimem status"])
    assert paused[0] == disabled[0] == "info" and "Captured through:" in paused[1], (paused, disabled)
    assert json.loads(settings_path.read_text())[str(original)]["capture"]["head"] == second, disabled
    (original / "app.py").write_text("# Another change after disabling capture\n")
    commit("A new commit with Git archive off")
    ((kind, disabled),) = run(original, ["/aimem status"])
    assert kind == "info" and "Captured through:" in disabled, disabled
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
    git("-c", "user.name=Test", "-c", "user.email=test@example.test", "commit", "--allow-empty", "-qm",
        "Establish a synthetic checkout baseline before portable binding", repo=linked)
    fresh_agent = root / "other-agent"
    (fresh_agent / "extensions").mkdir(parents=True)
    (fresh_agent / "extensions" / EXTENSION.name).symlink_to(EXTENSION)
    (before, bound, after) = run(linked, ["/aimem status", f"/aimem project bind {portable_id}", "/aimem status"],
                                codes_db=imported, profile=fresh_agent)
    assert "Current project records: 0" in before[1] and portable_id not in before[1], before
    assert "Capture database:" in before[1], before
    assert bound[0] == after[0] == "info" and portable_id in after[1], (bound, after)
    assert "Current project records: 1" in after[1] and "Git archive: on by default (not initialized)" in after[1], after
    bound_agent = root / "bound-agent"
    (bound_agent / "extensions").mkdir(parents=True)
    (bound_agent / "extensions" / EXTENSION.name).symlink_to(EXTENSION)
    bound_db = root / "bound.db"
    ((_, bound_status),) = run(linked, ["/aimem status"], codes_db=bound_db, profile=bound_agent)
    bound_id = next(line.split(": ", 1)[1] for line in bound_status.splitlines() if line.startswith("Project UUID:"))
    bound_wing = "pi_" + bound_id.replace("-", "")
    assert "Capture database:" in bound_status, bound_status
    ((kind, wrong_db),) = run(linked, ["/aimem project bind 00000000-0000-4000-8000-000000000001"],
                               codes_db=imported, profile=bound_agent)
    assert kind == "error" and "database pinned" in wrong_db, wrong_db
    assert mcp("aimem_add_drawer", codes_db=bound_db, wing=bound_wing, room="experience",
               content="Existing bound checkout record", source_file=f"aimem-project:{bound_id}", added_by="aimem-pi")["added"]
    ((kind, refused),) = run(linked, ["/aimem project bind 00000000-0000-4000-8000-000000000001"],
                              codes_db=bound_db, profile=bound_agent)
    assert kind == "error" and "already has records" in refused, refused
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
    settings = json.loads(settings_path.read_text())
    settings[str(original)].pop("capture", None)
    settings_path.write_text(json.dumps(settings))
    ((enabled_kind, enabled_status),) = run(original, ["/aimem status"], database=None)
    assert enabled_kind == "info" and "Git archive: on" in enabled_status
    (original / "app.py").write_text("# Portable patch fixture\n")
    sha = commit("Portable fastforward fixture")
    ((_, portable_status),) = run(original, ["/aimem status"], database=None)
    assert sha in portable_status
    settings = json.loads(settings_path.read_text())
    settings[str(original)]["capture"]["head"] = git("rev-parse", "HEAD^")
    settings_path.write_text(json.dumps(settings))
    ((kind, retry),) = run(original, ["/aimem status"], database=None)
    assert kind == "info" and sha in retry, retry
    assert json.loads(settings_path.read_text())[str(original)]["capture"]["head"] == sha
    output = mcp("aimem_search", codes_db=codes_db, query=sha, wing=portable_wing, room="commits")
    assert len(output["results"]) == 1 and f"Commit: {sha}" in output["results"][0]["content"], output
    assert mcp("aimem_status")["total_drawers"] == 5  # Legacy database remains separate.

    auto, other = (root / "auto", root / "auto-other")
    auto_db = root / "auto.db"

    def auto_commit(repo, message):
        (repo / "fixture.txt").write_text(message)
        return commit(message, repo=repo)

    def auto_drawers():
        return mcp("aimem_status", database=auto_db)["total_drawers"]

    auto_heads = []
    for repo in (auto, other):
        git("init", "-q", "-b", "main", str(repo))
        baseline = auto_commit(repo, "Existing commit is not backfilled")
        ((_, capture),) = run(repo, ["/aimem status"], database=auto_db)
        assert baseline in capture and "Capture ref: refs/heads/main" in capture, capture
        auto_heads.append(baseline)
    assert auto_drawers() == 0
    first_auto = auto_commit(auto, "Auto capture after baseline without sync or model")
    ((_, captured),) = run(auto, ["/aimem status"], database=auto_db)
    assert first_auto in captured and auto_drawers() == 1, captured
    assert run(auto, ["/aimem off"], database=auto_db) == [("info", "AiMem mode: off")]
    paused_settings = settings_path.read_bytes()
    skipped_auto = auto_commit(auto, "Skip commit while globally off")
    skipped_other = auto_commit(other, "Skip commit in other checkout while globally off")
    assert run(other, [None, "/aimem status"], database=auto_db) == [("info", "AiMem mode: off")]
    assert settings_path.read_bytes() == paused_settings and auto_drawers() == 1
    _, capture = run(auto, ["/aimem on", "/aimem status"], database=auto_db)
    assert skipped_auto in capture[1] and auto_drawers() == 1, capture
    ((_, capture),) = run(other, ["/aimem status"], database=auto_db)
    assert skipped_other in capture and auto_drawers() == 1, capture

    git("switch", "-qc", "different", repo=auto)
    different = auto_commit(auto, "Do not move cursor to another branch")
    ((kind, paused_ref),) = run(auto, ["/aimem status"], database=auto_db)
    assert kind == "info" and "Captured through:" in paused_ref, paused_ref
    assert json.loads(settings_path.read_text())[str(auto)]["capture"]["head"] == skipped_auto
    git("switch", "-q", "main", repo=auto)
    new_auto = auto_commit(auto, "Archive new commit after resume")
    ((kind, paused_db),) = run(auto, ["/aimem status"], database=root / "wrong-auto.db")
    assert kind == "info" and json.loads(settings_path.read_text())[str(auto)]["capture"]["head"] == skipped_auto, paused_db
    ((_, capture),) = run(auto, ["/aimem status"], database=auto_db)
    assert new_auto in capture and auto_drawers() == 2, capture
    auto_wing = "pi_" + hashlib.sha256(str(auto).encode()).hexdigest()[:20]
    for oid in (*auto_heads, skipped_auto, different, first_auto, new_auto):
        hits = mcp("aimem_search", database=auto_db, query=oid, wing=auto_wing, room="commits")["results"]
        assert sum(f"\nCommit: {oid}\n" in hit["content"] for hit in hits) == int(oid in (first_auto, new_auto)), (oid, hits)

    settings = json.loads(settings_path.read_text())
    settings[str(other)]["captureDisabled"] = True
    settings[str(other)].pop("capture", None)
    settings_path.write_text(json.dumps(settings))
    auto_commit(other, "Never archive while opted out")
    state, repeated_state = run(other, ["/aimem status", "/aimem status"], database=auto_db)
    assert state[0] == repeated_state[0] == "info" and "Git archive: off for this project" in state[1], (state, repeated_state)
    other_settings = json.loads(settings_path.read_text())[str(other)]
    assert other_settings["captureDisabled"] is True and "capture" not in other_settings and auto_drawers() == 2

    requests = []
    classifier_requests = []
    classifier_cases = {
        "Allow a fixture card": ("Keep a retry fixture next to its isolated smoke test.", "allow"),
        "Block a fixture card": ("The private fixture roster links Jo Test to a medical appointment.", "block"),
        "Reject a fixture on classifier failure": ("Use the isolated fixture to assess the cold cache.", None),
    }
    scoped_lesson = "Use the synthetic fixture before retrying the isolated lookup."
    headless_lesson = "Run the synthetic smoke check before enabling its fallback."
    mcp_prefix = "mcp__aimem_local_coding_memory__aimem_"

    class ScriptedModel(BaseHTTPRequestHandler):
        def do_POST(self):
            request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            if self.path == "/v1/systemone":
                classifier_requests.append(request)
                assert request.keys() == {"model", "state", "questions"}, request
                assert request["model"] == "jev-latest" and request["state"].keys() == {"card"}, request
                question = request["questions"]["privacy"]
                assert question["type"] == "choice" and set(question["criteria"]) == {"allow", "block"}, question
                choice = dict(classifier_cases.values())[request["state"]["card"]]
                if choice is None:
                    self.send_error(503)
                    return
                answer = {"type": "choice", "choice": choice,
                          "probabilities": {"allow": float(choice == "allow"), "block": float(choice == "block")},
                          "confidence": 1}
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.end_headers()
                self.wfile.write(json.dumps({"answers": {"privacy": answer}}).encode())
                return
            requests.append(request)
            last_user = next(message["content"] for message in reversed(request["messages"]) if message["role"] == "user")
            results = [message for message in request["messages"] if message["role"] == "tool"]
            delta, reason = {"role": "assistant", "content": "OK"}, "stop"
            steps = []
            if revoke_prompt in str(last_user):
                steps = [("status", {}), ("add_drawer", {"content": "synthetic revoked card", "wing": "ignored", "room": "ignored"})]
                if len(results) == 1:
                    revoke_waiting.set()
                    assert revoke_release.wait(timeout=10), "Pi did not switch off before the model released the call"
            elif privacy_prompt in str(last_user):
                steps = [
                    ("status", {}),
                    ("search", {"query": "aimemprivacyfixture"}),
                    ("add_drawer", {"content": 'DB_PASSWORD="fixture-rejected-value"', "wing": "ignored", "room": "ignored"}),
                ]
            elif save_prompt in str(last_user):
                spoofed = {"wing": "foreign", "room": "commits", "source_file": "foreign", "added_by": "foreign"}
                steps = [
                    ("add_drawer", {"content": "unverified fixture must not persist", **spoofed}),
                    ("status", {}),
                    ("add_drawer", {"content": "oversize fixture " * 100, **spoofed}),
                    ("add_drawer", {"content": f"  {scoped_lesson}  ", **spoofed}),
                    ("add_drawer", {"content": "second fixture must not persist", **spoofed}),
                ]
            elif case := next((pair for prompt, pair in classifier_cases.items() if prompt in str(last_user)), None):
                steps = [("status", {}), ("add_drawer", {"content": case[0], "wing": "ignored", "room": "ignored"})]
            elif headless_prompt in str(last_user):
                if not results:
                    auto_commit(auto, "Archive synthetic headless commit at agent settle")
                steps = [("status", {}), ("add_drawer", {"content": headless_lesson, "wing": "ignored", "room": "ignored"})]
            if len(results) < len(steps):
                name, arguments = steps[len(results)]
                delta = {"role": "assistant", "tool_calls": [{"index": 0, "id": f"fixture-{name}-{len(results)}", "type": "function",
                         "function": {"name": mcp_prefix + name, "arguments": json.dumps(arguments)}}]}
                reason = "tool_calls"
            chunk = {"id": "mock", "object": "chat.completion.chunk", "model": "scripted", "created": 1,
                     "choices": [{"index": 0, "delta": delta, "finish_reason": reason}]}
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            self.wfile.write(f"data: {json.dumps(chunk)}\n\ndata: [DONE]\n\n".encode())

        def log_message(self, *_args):
            pass

    with ThreadingHTTPServer(("127.0.0.1", 0), ScriptedModel) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        (fresh_agent / "models.json").write_text(json.dumps({"providers": {"fixture": {
            "baseUrl": f"http://127.0.0.1:{server.server_port}/v1", "api": "openai-completions", "apiKey": "fake-key",
            "models": [{"id": "scripted"}],
        }, "api-decisions": {
            "baseUrl": f"http://127.0.0.1:{server.server_port}/v1", "apiKey": "fake-key",
            "models": [{"id": "jev-latest", "type": "classifier", "api": "typesafe-system-one", "contextWindow": 64000, "input": ["text"]}],
        }}}))
        (fresh_agent / "mcp.json").write_text(json.dumps({"mcpServers": {"unrelated": {
            "command": aimem, "args": ["--mcp", "--plain", "--db-path", str(root / "unrelated.db")],
            "exposure": "hidden", "toolExposure": {"aimem_status": "direct"},
        }}}))
        no_work_db = root / "off-model.db"
        on, off, restored, paused = run(linked, ["/aimem", "On turn", "/aimem off", "Off turn",
                                               "/aimem on", "Restored turn", "/aimem off",
                                               None, "New session off turn"],
                                        profile=fresh_agent, model="fixture/scripted")
        assert on[0] == restored[0] == "info" and "AiMem mode: on" in on[1] and restored == ("info", "AiMem mode: on") and off == paused == ("info", "AiMem mode: off")
        run(linked, ["Persisted off turn"], profile=fresh_agent, model="fixture/scripted", database=no_work_db)
        save_messages = []
        run(linked, ["/aimem on", revoke_prompt], profile=fresh_agent, model="fixture/scripted", attached=save_messages)
        assert mcp("aimem_status")["total_drawers"] == 5  # Turning off blocked the in-flight model's proposed save.
        clean_card = "aimemprivacyfixture: keep the clean card"
        suspect_card = "aimemprivacyfixture aimemhiddenonly " + "x " * 650 + fake_token
        for card in (clean_card, suspect_card):
            assert mcp("aimem_add_drawer", wing=wing, room="experience", content=card,
                       source_file=str(original), added_by="fixture")["added"]
        def raw_matches(query):
            return [entry["content"] for entry in mcp("aimem_search", query=query, wing=wing, room="experience")["results"]]

        assert sorted(raw_matches("aimemprivacyfixture")) == sorted([clean_card, suspect_card]), raw_matches("aimemprivacyfixture")
        assert raw_matches("aimemhiddenonly") == [suspect_card]
        def decline_safe_inspect(event):
            serialized = json.dumps(event)
            assert "aimemhiddenonly" not in serialized and fake_token not in serialized, event
            if event["method"] == "select":
                return {"value": event["options"][0]}
            assert event["method"] == "confirm", event
            return {"confirmed": False}

        inspected = []
        run(original, ["/aimem on", "/aimem inspect aimemhiddenonly"], profile=fresh_agent,
            pick=decline_safe_inspect, attached=inspected)
        assert not inspected
        privacy_messages = []
        run(original, [privacy_prompt], profile=fresh_agent, model="fixture/scripted", attached=privacy_messages,
            privacy_classifier="api-decisions/jev-latest")
        assert not classifier_requests  # Local filtering rejected the card before the provider could see it.
        search_result = next(msg for msg in privacy_messages if msg.get("toolName") == mcp_prefix + "search")
        search_text = search_result["content"][0]["text"]
        assert not search_result["isError"] and "aimemhiddenonly" not in search_text and fake_token not in search_text, search_result
        assert [result["content"] for result in json.loads(search_text)["results"]] == [clean_card], search_result
        rejected = next(msg for msg in privacy_messages if msg.get("toolName") == mcp_prefix + "add_drawer")
        assert rejected["isError"] and "possible sensitive data" in rejected["content"][0]["text"], rejected
        assert "fixture-rejected-value" not in rejected["content"][0]["text"], rejected
        assert mcp("aimem_status")["total_drawers"] == 7  # Only the two fixtures were added.
        save_results = []
        run(original, [save_prompt], profile=fresh_agent, model="fixture/scripted", attached=save_results)
        unchecked, oversize, saved, limited = [msg for msg in save_results if msg.get("toolName") == mcp_prefix + "add_drawer"]
        assert unchecked["isError"] and "Call aimem_status" in unchecked["content"][0]["text"], unchecked
        assert oversize["isError"] and "1200 characters" in oversize["content"][0]["text"], oversize
        assert limited["isError"] and "one experience save attempt" in limited["content"][0]["text"], limited
        assert not saved["isError"], saved
        drawer = json.loads(saved["content"][0]["text"])["drawer"]
        assert (drawer["content"], drawer["wing"], drawer["room"], drawer["source_file"], drawer["added_by"]) == (
            scoped_lesson, wing, "experience", str(original), "aimem-pi"), drawer
        assert mcp("aimem_status")["total_drawers"] == 8

        # Real print mode has no extension UI. The fixture commits during the run, after session start.
        (agent / "models.json").write_bytes((fresh_agent / "models.json").read_bytes())
        printed = subprocess.run([pi, "--offline", "--print", "--no-session", "--no-approve", "--agent-dir", str(agent),
                                  "--model", "fixture/scripted", headless_prompt], cwd=auto, text=True, capture_output=True,
                                 env={**env, "AIMEM_DB_PATH": str(auto_db)}, timeout=30)
        assert printed.returncode == 0 and "OK" in printed.stdout, (printed.stdout, printed.stderr)
        headless_head = git("rev-parse", "HEAD", repo=auto)
        assert json.loads(settings_path.read_text())[str(auto)]["capture"]["head"] == headless_head
        assert auto_drawers() == 4  # One saved experience plus the one new archived commit.
        headless_saved = mcp("aimem_search", database=auto_db, query="synthetic smoke check", wing=auto_wing, room="experience")
        assert [hit["content"] for hit in headless_saved["results"]] == [headless_lesson], headless_saved
        assert not classifier_requests  # Registered model, no opt-in for ordinary saves.
        for prompt, (_, choice) in classifier_cases.items():
            gated = []
            run(original, [prompt], profile=fresh_agent, model="fixture/scripted", attached=gated,
                privacy_classifier="api-decisions/jev-latest")
            save = next(msg for msg in gated if msg.get("toolName") == mcp_prefix + "add_drawer")
            assert save["isError"] == (choice != "allow"), save
            if save["isError"]:
                assert "optional privacy classifier did not allow" in save["content"][0]["text"], save
        assert [request["state"]["card"] for request in classifier_requests] == [card for card, _ in classifier_cases.values()]
        assert mcp("aimem_status")["total_drawers"] == 9  # Only the allow case persisted.
        server.shutdown()
    assert not no_work_db.exists()
    revoked = next(message for message in save_messages if message.get("toolName") == mcp_prefix + "add_drawer")
    assert revoked["isError"] and "AiMem is off" in revoked["content"][0]["text"], revoked
    assert len(requests) == 30, len(requests)
    aimem_tools = {"aimem_context_search", "aimem_context_read", "aimem_tool_recall"} | {
        f"mcp__aimem_local_coding_memory__aimem_{tool}" for tool in ("status", "search", "add_drawer")
    }
    for i, request in enumerate(requests[:8]):
        tools = {tool["function"]["name"] for tool in request["tools"]}
        assert {"read", "mcp__unrelated__aimem_status"} <= tools, tools
        system = "\n".join(str(message["content"]) for message in request["messages"]
                           if message["role"] in {"system", "developer"})
        if i in (0, 2, 5, 6):
            assert aimem_tools <= tools and "Use AiMem for a small project-scoped search" in system, (i, tools, system)
            assert "Use aimem_tool_recall" in system and "current work verifies a short, clearly reusable lesson" in system, (i, system)
        else:
            assert not aimem_tools & tools and "Use AiMem for a small project-scoped search" not in system, (i, tools, system)
            assert "Use aimem_context_search" not in system and "Use aimem_tool_recall" not in system, (i, system)


if __name__ == "__main__":
    pi = shutil.which("pi")
    aimem = shutil.which(os.environ.get("AIMEM_BIN") or "aimem")
    assert pi and aimem, "Put pi and aimem on PATH first."
    with tempfile.TemporaryDirectory() as directory:
        check(Path(directory).resolve(), pi, aimem)
    print("Pi RPC/print: default archives, pause/resume, opt-outs, scoped lesson saves, binding, inspect, and sensitive text passed")
