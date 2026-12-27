# AiMem Benchmarks

This directory contains reproducible memory retrieval benchmarks.

The first committed benchmark is intentionally tiny: a 9-question English /
Chinese / Japanese text fixture used to prove the harness and expose language
regressions before we wire LongMemEval-scale or multimodal runs.

## MCP Plain vs. RAG (AiMem 0.6.0)

**Both modes ranked the right record first on all 18 same-language questions.
RAG found the right record in the top five for 9/9 translated questions,
compared with 0/9 for Plain.** Median warm queries took 113–116 ms in RAG and
about 0.48 ms in Plain on this machine.

### Retrieval quality

Both modes searched the **same 18 drawers**, seeded once through RAG with
verified 768-dimensional EmbeddingGemma 2 ONNX Q8 vectors. Each of the two
existing fixtures contributes nine sessions. Questions search all nine
sessions in their own wing/room, without a language filter. The attachment
fixture uses supplied truth text; no files are opened or extracted. The nine
cross-language questions translate the text fixture questions (English →
Chinese, Chinese → Japanese, Japanese → English) and keep the original
expected session IDs. No model-generated answers are scored.

| Question set | Questions | Plain R@1 | RAG R@1 | Plain R@5 | RAG R@5 | Plain MRR@5 | RAG MRR@5 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Same-language text | 9 | 9/9 | 9/9 | 9/9 | 9/9 | 1.000 | 1.000 |
| Same-language attachment text | 9 | 9/9 | 9/9 | 9/9 | 9/9 | 1.000 | 1.000 |
| Translated text questions | 9 | 0/9 | 2/9 | 0/9 | 9/9 | 0.000 | 0.509 |
| **Total** | **27** | **18/27** | **20/27** | **18/27** | **27/27** | **0.667** | **0.836** |

`R@k` counts questions with the expected session in the first *k* results.
`MRR@5` averages `1 / rank` for the first correct hit, with zero for a miss.
Repeated queries measure latency, not extra quality samples.

### MCP latency

Measured on 2026-12-23 with the optimized AiMem 0.6.0 build on Linux
x86-64 (AMD Ryzen 5 5600G), with the model already cached on disk. Time is from
sending one `aimem_search` request to receiving the response over local stdio.
First-search timing uses a fresh server after `initialize` and `aimem_status`;
it includes lazy model loading, not server startup or model download. Warm
queries run sequentially in that same process. Two independent runs produced
identical ranks; the table shows the range of their latency summaries, not a
confidence interval. Each run alternated mode order across six paired trials
and measured six first searches and 324 warm searches per mode.

| Mode | First search p50 (ms) | Warm p50 (ms) | Warm p95 (ms) |
| --- | ---: | ---: | ---: |
| Plain (`--mcp`) | 1.233–1.271 | 0.477–0.481 | 6.425–6.426 |
| RAG (`--mcp --rag`) | 930.059–933.787 | 112.986–115.641 | 120.428–122.552 |

Compared with [AiMem 0.5.5 on the same fixture](https://github.com/v1cc0/aimem/blob/cdb2e52/benchmarks/BENCHMARKS.md),
Plain found 0/9 translated questions in the top five instead of 2/9. RAG
still found 9/9, with translated-question MRR@5 up from 0.443 to 0.509.
0.6.0 fixes the scoped Turso `fts_score` planner error seen in 0.5.5;
the keyword fallback still handles empty FTS results and supported errors.
These results measure end-to-end MCP behavior on a small fixture, not isolated
FTS or vector performance. Do not generalize them to large databases.

### Reproduce

Run from the repository root with the 0.6.0 binary and the model already in
the Hugging Face cache. For a current checkout, build the CLI with
`cargo build --release -p aimem-cli --features rag` before running this comparison:

```bash
RUST_LOG=error python3 benchmarks/mcp_modes.py /path/to/aimem
```

The [runner](mcp_modes.py) uses a temporary database and a loopback model
endpoint to avoid downloading weights. It checks that every RAG result set
contains vector-ranked evidence and prints per-question ranks and summary
metrics as JSON. The recorded run sets `RUST_LOG=error` to exclude warning
output from timing; use `RUST_LOG=warn` to see fallback diagnostics. It does not
measure ingestion speed, concurrent clients, or first-time downloads.

## Micro tri-language benchmark

Keyword-only, no embedding model:

```bash
cargo run -p aimem-bench -- tri-memory \
  --dataset benchmarks/fixtures/tri_memory_micro.jsonl \
  --mode keyword-only \
  --top-k 10 \
  --out benchmarks/results_tri_keyword_only.jsonl
```

Hybrid search, current local AiMem embedder (`onnx-community/embeddinggemma-2-ONNX`,
Q8 text weights, 768 dimensions) plus keyword fusion:

```bash
cargo run -p aimem-bench --features rag -- tri-memory \
  --dataset benchmarks/fixtures/tri_memory_micro.jsonl \
  --mode hybrid \
  --top-k 10 \
  --out benchmarks/results_tri_hybrid.jsonl
```

Each run writes:

- per-question JSONL rows at `--out`;
- aggregate metrics at `<out>.summary.json`.

The committed fixture is small enough for CI once the benchmark command is wired
into the workflow. Larger LongMemEval and multimodal result files should not be
committed until size and license boundaries are checked.

## Deterministic multimodal truth-text benchmark

This fixture models the "extraction already succeeded" upper bound for image,
scanned-PDF, and document memories in English / Chinese / Japanese. It does not
read the referenced attachment paths and does not call a remote multimodal model;
the fixture `truth_text` is rendered as the already-extracted evidence.

```bash
cargo run -p aimem-bench -- tri-memory \
  --dataset benchmarks/fixtures/multimodal_truth_micro.jsonl \
  --mode keyword-only \
  --top-k 10 \
  --out benchmarks/results_mm_truth_keyword_only.jsonl

cargo run -p aimem-bench --features rag -- tri-memory \
  --dataset benchmarks/fixtures/multimodal_truth_micro.jsonl \
  --mode hybrid \
  --top-k 10 \
  --out benchmarks/results_mm_truth_hybrid.jsonl
```

Recorded micro results (hybrid rows used the previous MiniLM model; these are
not EmbeddingGemma 2 measurements):

| Dataset | Mode | R@1 | R@5 | Note |
|---|---:|---:|---:|---|
| `tri_memory_micro` | keyword-only | 1.000 | 1.000 | Unicode/CJK n-gram fallback is active. |
| `tri_memory_micro` | hybrid | 1.000 | 1.000 | Tiny smoke fixture, not a public quality claim. |
| `multimodal_truth_micro` | keyword-only | 1.000 | 1.000 | Post-extraction attachment truth text is retrievable without embeddings. |
| `multimodal_truth_micro` | hybrid | 1.000 | 1.000 | Keyword score now participates in hybrid ordering instead of rank-only RRF. |
