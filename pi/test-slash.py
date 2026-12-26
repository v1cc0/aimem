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
    agent.mkdir()
    db = root / "memory.db"
    env = {"PATH": os.environ["PATH"], "HOME": str(home),
           "AIMEM_BIN": aimem, "AIMEM_DB_PATH": str(db)}
    original, linked, occupied = [root / name for name in ("api", "api-next", "api-other")]
    for repo in (original, linked, occupied):
        subprocess.run(["git", "init", "-q", str(repo)], env=env, check=True)

    # Seed records using the pre-slash-command Wing and source conventions.
    requests = []
    for i, repo in enumerate((original, occupied), 1):
        wing = "pi_" + hashlib.sha256(str(repo.resolve()).encode()).hexdigest()[:20]
        requests.append(json.dumps({"jsonrpc": "2.0", "id": i, "method": "tools/call", "params": {
            "name": "aimem_add_drawer", "arguments": {"wing": wing, "room": "experience",
                "content": f"Isolated regression card {i}", "source_file": str(repo.resolve()),
                "added_by": "aimem-pi"}}}))
    seeded = subprocess.run([aimem, "--mcp", "--plain"], env=env, text=True,
                            input="\n".join(requests) + "\n", capture_output=True, check=True, timeout=15)
    assert len(seeded.stdout.splitlines()) == 2, seeded
    for line in seeded.stdout.splitlines():
        assert json.loads(json.loads(line)["result"]["content"][0]["text"])["added"] is True

    def run(repo, commands):
        args = [pi, "--offline", "--mode", "rpc", "--no-session", "--no-extensions",
                "--agent-dir", str(agent), "-e", str(EXTENSION)]
        with subprocess.Popen(args, cwd=repo, env=env, text=True, stdin=subprocess.PIPE,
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
                        if event.get("method") == "notify":
                            notice = event
                        if event["type"] == "response" and event["id"] == str(i):
                            assert event["success"] and event["data"]["disposition"] == "handled", event
                            assert notice is not None, command
                            messages.append((notice["notifyType"], notice["message"]))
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
        f"/aimem project set path {occupied}", f"/aimem project set path {linked}", "/aimem mode fastforward",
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
    assert "synthetic-secret" not in (agent / "aimem-projects.json").read_text()


if __name__ == "__main__":
    pi = shutil.which("pi")
    aimem = shutil.which("aimem")
    assert pi and aimem, "Put pi and aimem on PATH first."
    with tempfile.TemporaryDirectory() as directory:
        check(Path(directory).resolve(), pi, aimem)
    print("Pi RPC: status, legacy records, project binding, credential removal, and no-model dispatch passed")
