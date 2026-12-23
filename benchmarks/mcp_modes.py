#!/usr/bin/env python3
"""Compare AiMem's Plain and RAG MCP search over one vector-backed fixture DB."""

from contextlib import contextmanager
import json
import math
import os
from pathlib import Path
import random
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import perf_counter_ns


FIXTURES = Path(__file__).with_name("fixtures")
MODES = {"plain": [], "rag": ["--rag"]}
PAIRS = 6
SWEEPS = 2
TOP_K = 5
CROSS_LANGUAGE = {
    "tri_en_degree": "我毕业时拿的是什么学位？",
    "tri_en_drink": "我晚饭后通常喝什么？",
    "tri_en_assistant": "你给我的酸面团酵种建议了什么名字？",
    "tri_zh_drink": "普段好んで飲むものは何ですか？",
    "tri_zh_pet": "私の猫の名前は何ですか？",
    "tri_zh_assistant": "新しいプロジェクトにどんなコードネームを勧めましたか？",
    "tri_ja_drink": "What do I like to drink in the morning?",
    "tri_ja_pet": "What is my dog's name?",
    "tri_ja_assistant": "What title did you suggest for my travel plan?",
}


def load_cases():
    drawers, cases = {}, []
    for wing, filename in (("text", "tri_memory_micro"), ("truth_text", "multimodal_truth_micro")):
        for line in (FIXTURES / f"{filename}.jsonl").read_text(encoding="utf-8").splitlines():
            row = json.loads(line)
            for session in row["haystack_sessions"]:
                lines = [f'{turn["role"]}: {turn["content"]}' for turn in session["turns"]]
                lines.extend(part["truth_text"] for part in session["attachments"])
                key = (wing, session["session_id"])
                content = "\n".join(lines)
                prior = drawers.setdefault(key, content)
                assert prior == content, key
            question_id = row["question_id"]
            expected = row["expected_session_ids"]
            cases.append((wing, question_id, row["question"], expected, wing))
            if question_id in CROSS_LANGUAGE:
                cases.append(("cross_language", question_id, CROSS_LANGUAGE[question_id], expected, wing))
    assert len(drawers) == 18 and len(cases) == 27
    assert all(expected and all((wing, sid) in drawers for sid in expected)
               for _, _, _, expected, wing in cases)
    return drawers, cases


@contextmanager
def server(binary, db, mode):
    # Cached files resolve locally; do not let benchmark requests download weights.
    env = {**os.environ, "HF_ENDPOINT": "http://127.0.0.1:1"}
    with subprocess.Popen(
        [binary, "--mcp", "--db-path", str(db), *MODES[mode]],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8", env=env,
    ) as proc:
        def request(method, params=None, notification=False):
            data = {"jsonrpc": "2.0", "method": method, "params": params or {}}
            if not notification:
                data["id"] = 1  # Exactly one request is outstanding.
            line = json.dumps(data, ensure_ascii=False) + "\n"
            start = perf_counter_ns()
            proc.stdin.write(line)
            proc.stdin.flush()
            if notification:
                return None
            line = proc.stdout.readline()
            elapsed = (perf_counter_ns() - start) / 1e6
            if not line:
                raise RuntimeError(f"{mode} server exited during {method}")
            reply = json.loads(line)
            if reply.get("id") != 1 or "error" in reply:
                raise RuntimeError(f"{mode} {method}: {reply}")
            return reply["result"], elapsed

        def call(name, **arguments):
            result, elapsed = request("tools/call", {"name": name, "arguments": arguments})
            if result.get("isError"):
                raise RuntimeError(f"{mode} {name}: {result}")
            return json.loads(result["content"][0]["text"]), elapsed

        try:
            info, _ = request("initialize")
            request("notifications/initialized", notification=True)
            yield info["serverInfo"]["version"], call
        finally:
            proc.stdin.close()
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


def search(call, mode, case):
    group, question_id, query, expected, wing = case
    response, ms = call("aimem_search", query=query, wing=wing, room="sessions", limit=TOP_K)
    results = response["results"]
    if mode == "rag":
        assert response["strategy"] == "hybrid" and any(
            hit.get("semantic_similarity") is not None for hit in results
        ), response
    else:
        assert response["strategy"] in {"keyword", "none"} and "semantic_error" not in response, response
    assert len(results) <= TOP_K and all(
        hit["wing"] == wing and hit["room"] == "sessions" for hit in results
    ), response
    rank = next((i for i, hit in enumerate(results, 1) if hit["source_file"] in expected), None)
    return (group, question_id), rank, ms


def latency(values):
    return {"n": len(values), "p50_ms": round(median(values), 3),
            "p95_ms": round(sorted(values)[math.ceil(0.95 * len(values)) - 1], 3)}


def quality(ranks):
    return {"n": len(ranks), "r_at_1": sum(rank == 1 for rank in ranks) / len(ranks),
            "r_at_5": sum(rank is not None for rank in ranks) / len(ranks),
            "mrr_at_5": sum(1 / rank for rank in ranks if rank) / len(ranks)}


def benchmark(binary, db):
    drawers, cases = load_cases()
    with server(binary, db, "rag") as (version, call):
        for (wing, session_id), content in drawers.items():
            result, _ = call("aimem_add_drawer", wing=wing, room="sessions", content=content,
                             source_file=session_id)
            assert result["added"] and result["embedding_stored"], (session_id, result)
        status, _ = call("aimem_status")
        assert status["total_drawers"] == len(drawers) and status["embedding_profile"]["dimension"] == 768, status
        profile = status["embedding_profile"]

    first, warm, ranks = ({mode: [] for mode in MODES}, {mode: [] for mode in MODES},
                          {mode: {} for mode in MODES})
    rng = random.Random(20261223)
    for pair in range(PAIRS):
        sequences = [rng.sample(cases, len(cases)) for _ in range(SWEEPS)]
        order = list(MODES) if pair % 2 == 0 else list(reversed(MODES))
        for mode in order:
            with server(binary, db, mode) as (reported_version, call):
                status, _ = call("aimem_status")
                assert reported_version == version and status["mode"] == mode, status
                _, _, ms = search(call, mode, cases[0])
                first[mode].append(ms)
                for sequence in sequences:
                    for case in sequence:
                        key, rank, ms = search(call, mode, case)
                        prior = ranks[mode].setdefault(key, rank)
                        assert prior == rank, (mode, key)
                        warm[mode].append(ms)

    summary = {"aimem_version": version, "embedding_profile": profile, "drawers": len(drawers)}
    for mode in MODES:
        summary[mode] = {
            "first_search": latency(first[mode]), "warm_search": latency(warm[mode]),
            "quality": {
                group: quality([rank for key, rank in ranks[mode].items()
                                if group == "all" or key[0] == group])
                for group in ("all", "text", "truth_text", "cross_language")
            },
            "ranks": {"/".join(key): rank for key, rank in sorted(ranks[mode].items())},
        }
    return summary


if __name__ == "__main__":
    if len(sys.argv) > 2:
        sys.exit(f"Usage: {sys.argv[0]} [path/to/aimem]")
    with TemporaryDirectory(prefix="aimem-mcp-benchmark-") as temp:
        print(json.dumps(benchmark(sys.argv[1] if len(sys.argv) == 2 else "aimem",
                                   Path(temp) / "palace.db"), indent=2))
