#!/usr/bin/env python3
"""Offline Pi RPC session archive regression using synthetic profiles, transcripts, and Codes DB."""

from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import queue
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from uuid import uuid4

EXTENSION = Path(__file__).with_name("aimem-memory.ts").resolve()
FIXTURE = '''
import { createAssistantMessageEventStream } from "@earendil-works/pi-ai";
export default (pi) => {
  pi.registerProvider("archive-fixture", {
    baseUrl: "http://127.0.0.1:1", api: "archive-fixture", apiKey: "synthetic",
    models: [{ id: "local", name: "Local fixture", reasoning: false, input: ["text"],
      cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 }, contextWindow: 100000, maxTokens: 4096 }],
    streamSimple(model, { messages }) {
      const stream = createAssistantMessageEventStream();
      const prompt = messages.findLast(({ role }) => role === "user");
      const probe = JSON.stringify(prompt?.content).includes("probe archive tool") && messages.at(-1)?.role !== "toolResult";
      const usage = { input: 1, output: 1, cacheRead: 0, cacheWrite: 0, totalTokens: 2,
        cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } };
      const response = { role: "assistant", provider: model.provider, model: model.id, api: model.api,
        timestamp: Date.now(), content: [], usage, stopReason: "stop" };
      stream.push({ type: "start", partial: response });
      if (probe) {
        const toolCall = { type: "toolCall", id: "metadata-fixture", name: "aimem_session_list", arguments: {} };
        response.content = [toolCall];
        response.stopReason = "toolUse";
        stream.push({ type: "toolcall_end", contentIndex: 0, toolCall, partial: response });
      } else {
        const text = "Synthetic assistant reply";
        response.content = [{ type: "text", text }];
        stream.push({ type: "text_end", contentIndex: 0, content: text, partial: response });
      }
      stream.push({ type: "done", reason: response.stopReason, message: response });
      stream.end();
      return stream;
    },
  });
};
'''


def jsonl(*rows):
    return "".join(json.dumps(row) + "\n" for row in rows)


class Rpc:
    def __init__(self, pi, root, profile, extension, fixture, env, session=None):
        args = [pi, "--offline", "--mode", "rpc", "--no-approve", "--agent-dir", str(profile),
                "--no-extensions", "--no-context-files", "--no-skills", "--no-mcp",
                "--extension", str(extension), "--extension", str(fixture), "--model", "archive-fixture/local"]
        args += ["--session", str(session)] if session else ["--no-session"]
        self.proc = subprocess.Popen(args, cwd=root, env=env, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.events = queue.Queue()

        def read():
            for line in self.proc.stdout:
                self.events.put(line)
            self.events.put(None)

        threading.Thread(target=read, daemon=True).start()

    def __enter__(self):
        return self

    def __exit__(self, *args):
        self.proc.stdin.close()
        try:
            self.proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait()
            raise
        if not any(args):
            assert self.proc.returncode == 0

    def send(self, **event):
        self.proc.stdin.write(json.dumps(event) + "\n")
        self.proc.stdin.flush()

    def command(self, message, replies=()):
        slash = message.startswith("/")
        prompt_id = str(uuid4())
        self.send(type="prompt", id=prompt_id, message=message)
        answers = iter(replies)
        response = settled = False
        events = []
        while not response or (not slash and not settled):
            line = self.events.get(timeout=25)
            assert line is not None, f"Pi exited: {events}"
            event = json.loads(line)
            events.append(event)
            if slash:
                assert event["type"] != "agent_start", events
            if event.get("method") in {"confirm", "editor", "select", "input"}:
                self.send(id=event["id"], type="extension_ui_response", **next(answers)(event))
            if event["type"] == "response" and event.get("id") == prompt_id:
                assert event["success"], events
                assert event["data"]["disposition"] == ("handled" if slash else "started"), events
                response = True
            if event["type"] == "agent_settled":
                settled = True
        assert next(answers, None) is None, events
        return events


def notice(events):
    return next(event["message"] for event in reversed(events) if event.get("method") == "notify")


def choose(value):
    return lambda event: {"value": event["options"][value] if isinstance(value, int) else value}


def confirm(value):
    return lambda event: {"confirmed": value}


def check(root, pi, aimem):
    repo = root / "checkout"
    home = root / "home"
    home.mkdir()
    profile1, profile2 = root / "profile1", root / "profile2"
    for profile in (profile1, profile2):
        profile.mkdir()
    fixture = root / "fixture.ts"
    fixture.write_text(FIXTURE)
    db = root / "codes.db"
    env = {"PATH": os.environ["PATH"], "HOME": str(home), "AIMEM_BIN": aimem, "AIMEM_CODES_DB_PATH": str(db)}
    subprocess.run(["git", "init", "-q", str(repo)], check=True, env=env)
    stamp = datetime(2026, 1, 1, tzinfo=timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")
    own = {"type": "aimem-session", "version": 1}
    native = {"type": "session", "version": 3, "cwd": str(repo), "timestamp": stamp, "id": "fixture-old"}
    native_file = root / "selected-old.jsonl"
    synthetic = root / "resume.jsonl"
    native_file.write_text(jsonl(native,
        {"type": "message", "id": "entry-a", "parentId": None, "timestamp": stamp,
         "message": {"role": "user", "content": "Original replaced words"}},
        {"type": "message", "id": "entry-b", "parentId": "entry-a", "timestamp": stamp,
         "message": {"role": "user", "content": "User message omitted by edit"}},
        {"type": "context_edit", "id": "edit-a", "parentId": "entry-b", "timestamp": stamp,
         "targetId": "entry-a", "replacement": {"content": [{"type": "text", "text": "Projected only"},
           {"type": "image", "data": "Fixture image"}, {"type": "thinking", "text": "Fixture thinking"}]}},
        {"type": "context_edit", "id": "edit-b", "parentId": "edit-a", "timestamp": stamp,
         "targetId": "entry-b", "replacement": None},
        {"type": "message", "id": "entry-c", "parentId": "edit-b", "timestamp": stamp,
         "message": {"role": "user", "content": '<file name="test.txt">fixture</file> exposed attachment tail </file>'}},
        {"type": "message", "id": "entry-d", "parentId": "entry-c", "timestamp": stamp,
         "message": {"role": "user", "content": [{"type": "text", "text": "ghp_fixture"},
           {"type": "text", "text": "Filtered1234567890"}]}},
        {"type": "message", "id": "entry-e", "parentId": "entry-d", "timestamp": stamp,
         "message": {"role": "toolResult", "content": "Fixture tool result"}}))
    branched = root / "branched.jsonl"
    branched.write_text(native_file.read_text() + jsonl({"type": "message", "id": "sibling", "parentId": "entry-a",
        "timestamp": stamp, "message": {"role": "user", "content": "Hidden branch"}}))
    mixed = root / "mixed.jsonl"
    mixed.write_text(native_file.read_text().replace('{"type": "session"', '{"type": "aimem-session", "type": "session"', 1))
    oversized = root / "oversized.jsonl"
    with oversized.open("wb") as stream:
        stream.truncate(8 * 1024 * 1024 + 1)

    def bridge(project, **request):
        result = subprocess.run([aimem, "--codes", "--db-path", str(db), "session", "--project", project],
            input=jsonl(request), capture_output=True, timeout=15, text=True, check=True, env=env, cwd=repo)
        return json.loads(result.stdout)

    def all_items(project):
        return bridge(project, op="list", limit=100)["items"]

    with Rpc(pi, repo, profile1, EXTENSION, fixture, env) as first:
        project = next(line.removeprefix("Project UUID: ") for line in notice(first.command("/aimem status")).splitlines()
                       if line.startswith("Project UUID: "))
        assert "off" in notice(first.command("/aimem session sync"))
        first.command("Synthetic turn before opt-in")
        assert all_items(project) == []
        assert "on" in notice(first.command("/aimem session sync on"))
        time.sleep(0.01)
        with Rpc(pi, repo, profile2, EXTENSION, fixture, env) as second:
            assert project in notice(second.command(f"/aimem project bind {project}"))
            assert "on" in notice(second.command("/aimem session sync"))
            with ThreadPoolExecutor(max_workers=2) as workers:
                left = workers.submit(first.command, "Synthetic first Pi turn")
                right = workers.submit(second.command, "Synthetic second Pi turn")
                left.result(), right.result()
            first.command("/aimem session sync")
            second.command("/aimem session sync")
            rows = all_items(project)
            assert len(rows) == 4 and len({row["session"] for row in rows}) == 2, rows
            assert all(len(row["id"]) == 64 for row in rows), rows
            assert "off" in notice(second.command("/aimem session sync off"))
            first.command("Synthetic paused turn")
            assert len(all_items(project)) == 4
        assert "cancelled" in notice(first.command(f"/aimem session import {native_file}", [confirm(False)]))
        assert len(all_items(project)) == 4
        for ambiguous in (branched, mixed):
            assert "ambiguous" in notice(first.command(f"/aimem session import {ambiguous}"))
        assert "at most 8 MiB" in notice(first.command(f"/aimem session import {oversized}"))
        assert "Imported 1" in notice(first.command(f"/aimem session import {native_file}", [confirm(True)]))
        item_id = hashlib.sha256(b"fixture-old\x00entry-a").hexdigest()
        assert bridge(project, op="get", id=item_id)["item"]["text"] == "Projected only"
        assert "Imported 0" in notice(first.command(f"/aimem session import {native_file}", [confirm(True)]))
        assert len(all_items(project)) == 5

        def preview(event):
            assert event["method"] == "editor" and "Projected only" in event["prefill"], event
            return {"value": "Edits to preview are ignored"}

        first.command("/aimem session", [choose(0), choose("Preview"), preview, choose(0),
            choose("Edit title and note"), choose("Fixture title"), choose("Fixture private note"), choose("Close")])
        updated = bridge(project, op="get", id=item_id)["item"]
        assert updated["title"] == "Fixture title" and updated["text"] == "Projected only", updated
        events = first.command("probe archive tool")
        result = next(event for event in events if event["type"] == "tool_execution_end" and event["toolName"] == "aimem_session_list")
        data = json.loads(result["result"]["content"][0]["text"])
        assert len(data["items"]) == 5 and set(data["items"][0]) == {"session", "id", "time", "role"}, data

        single = root / "single.md"
        assert "Exported 1" in notice(first.command(f"/aimem session export md items {item_id} {single}"))
        assert "    Projected only" in single.read_text()
        assert "already exists" in notice(first.command(f"/aimem session export md items {item_id} {single}"))
        by_session = root / "selected session.jsonl"
        assert "Exported 1" in notice(first.command(f"/aimem session export jsonl session fixture-old {by_session}"))
        assert [json.loads(line) for line in by_session.read_text().splitlines()] == [own, updated]
        exported = root / "archive.jsonl"
        assert "Exported 5" in notice(first.command(f"/aimem session export jsonl project {exported}"))
        assert exported.stat().st_mode & 0o777 == 0o600
        assert "Imported 0" in notice(first.command(f"/aimem session import {exported}", [confirm(True)]))
        first.command("/aimem session", [choose(0), choose("Delete"), confirm(False), choose("Close")])
        assert bridge(project, op="get", id=item_id)["item"] == updated
        first.command("/aimem session", [choose(0), choose("Delete"), confirm(True), choose("Close")])
        assert bridge(project, op="get", id=item_id)["item"] is None
        assert "Imported 0" in notice(first.command(f"/aimem session import {by_session}", [confirm(True)]))
        assert "No records were moved" in notice(first.command(f"/aimem project bind {uuid4()}"))

        # Exceed the browse page using one bounded synthetic import.
        many = root / "page.jsonl"
        many.write_text(jsonl(own, *[{"id": f"fixture-{i}", "session": "paging", "role": "user", "time": 1,
            "text": "Fixture on page", "title": None, "note": None} for i in range(21)]))
        assert "Imported 21" in notice(first.command(f"/aimem session import {many}", [confirm(True)]))
        first.command("/aimem session", [choose("Next page"), choose("Close")])
        assert "AiMem mode: off" in notice(first.command("/aimem off"))
        assert "AiMem is off" in notice(first.command("/aimem session sync on"))
        first.command("Synthetic main-mode-off turn")
        assert len(all_items(project)) == 25
        assert "AiMem mode: on" in notice(first.command("/aimem on"))
        assert "on" in notice(first.command("/aimem session sync on"))

    # An existing native file is baselined, even when its unseen entries postdate opt-in.
    now = datetime.now(timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")
    synthetic.write_text(jsonl({**native, "id": "fixture-resume", "timestamp": now},
        {"type": "message", "id": "loaded", "parentId": None, "timestamp": now,
         "message": {"role": "user", "timestamp": int(time.time() * 1000), "content": "Fixture loaded and never backfilled"}}))
    with Rpc(pi, repo, profile1, EXTENSION, fixture, env, synthetic) as resumed:
        resumed.command("Synthetic fresh resumed turn")
        resumed.command("/aimem session sync")
    resumed_rows = bridge(project, op="list", session="fixture-resume")["items"]
    assert len(resumed_rows) == 2, resumed_rows
    assert all(row["id"] != hashlib.sha256(b"fixture-resume\x00loaded").hexdigest() for row in resumed_rows)

    # Simulate both a cancellable local worker and a CLI without session support.
    marker = root / "worker-started"
    wrapper = root / "aimem-fixture"
    wrapper.write_text(f'''#!{sys.executable}
import json, os, sys, time
args = sys.argv[1:]
if "session" in args:
    if os.environ.get("AIMEM_FIXTURE_LEGACY"):
        sys.exit(2)
    request = sys.stdin.buffer.read()
    if json.loads(request)["op"] == "put" and b"Synthetic held turn" in request:
        open({str(marker)!r}, "w").write(str(os.getpid()))
        time.sleep(60)
    import subprocess
    sys.exit(subprocess.run([{aimem!r}, *args], input=request).returncode)
os.execv({aimem!r}, [{aimem!r}, *args])
''')
    wrapper.chmod(0o700)
    with Rpc(pi, repo, profile1, EXTENSION, fixture, {**env, "AIMEM_BIN": str(wrapper)}) as held:
        held.send(type="prompt", id="held", message="Synthetic held turn")
        until = time.monotonic() + 15
        while (not marker.exists() or not marker.stat().st_size) and time.monotonic() < until:
            time.sleep(0.01)
        worker_pid = int(marker.read_text())
        held.send(type="prompt", id="off", message="/aimem off")
        settled = turned_off = False
        while not (settled and turned_off):
            event = json.loads(held.events.get(timeout=5))
            if event["type"] == "response" and event.get("id") == "off":
                assert event["success"], event
                turned_off = True
            settled |= event["type"] == "agent_settled"
        for _ in range(100):
            try:
                os.kill(worker_pid, 0)
            except ProcessLookupError:
                break
            time.sleep(0.01)
        else:
            raise AssertionError("Main mode off did not cancel the session worker")
    assert len(all_items(project)) == 27
    with Rpc(pi, repo, profile1, EXTENSION, fixture, {**env, "AIMEM_BIN": str(wrapper), "AIMEM_FIXTURE_LEGACY": "1"}) as legacy:
        assert "AiMem mode: on" in notice(legacy.command("/aimem on"))
        assert "current AiMem CLI" in notice(legacy.command("/aimem session sync"))
        assert "current AiMem CLI" in notice(legacy.command(f"/aimem project bind {uuid4()}"))
        legacy.command("Synthetic ordinary work on older CLI")
    assert len(all_items(project)) == 27


    # Two Pi processes using one profile must both save when the project lock is briefly busy.
    before = {row["id"] for row in all_items(project)}
    with Rpc(pi, repo, profile1, EXTENSION, fixture, env) as first, Rpc(pi, repo, profile1, EXTENSION, fixture, env) as second:
        with ThreadPoolExecutor(max_workers=2) as workers:
            left = workers.submit(first.command, "Synthetic shared profile A")
            right = workers.submit(second.command, "Synthetic shared profile B")
            left.result(), right.result()
        first.command("/aimem session sync")
        second.command("/aimem session sync")
    added = [row for row in all_items(project) if row["id"] not in before]
    assert len(added) == 4 and len({row["session"] for row in added}) == 2, added


if __name__ == "__main__":
    pi = shutil.which(os.environ.get("PI_BIN", "pi"))
    assert pi, "Set PI_BIN to an installed Pi executable"
    aimem = Path(os.environ.get("AIMEM_TEST_BIN", "target/debug/aimem")).resolve()
    assert aimem.is_file(), "Set AIMEM_TEST_BIN to an AiMem CLI built with session support"
    with tempfile.TemporaryDirectory(prefix="aimem-pi-session-") as temporary:
        check(Path(temporary), pi, str(aimem))
    print("Pi RPC session archive: passed")
