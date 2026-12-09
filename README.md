# AiMem

**English** | [简体中文](https://github.com/v1cc0/aimem/blob/main/README.zh-CN.md) | [日本語](https://github.com/v1cc0/aimem/blob/main/README.ja.md)

[![crates.io: aimem-core](https://img.shields.io/crates/v/aimem-core)](https://crates.io/crates/aimem-core)
[![crates.io: aimem-cli](https://img.shields.io/crates/v/aimem-cli)](https://crates.io/crates/aimem-cli)

AiMem is Rust-first local memory infrastructure for AI agents.

It stores long-term memory in a single Turso database and exposes:

- `aimem-core` — storage, mining, search, memory layers, knowledge graph
- `aimem` — CLI and stdio MCP server

## 0.5.0 upgrade: breaking changes

- **New embedding model:** local MiniLM `384d` / fastembed is replaced by EmbeddingGemma 2 ONNX Q8 `768d`. Old vectors and remote Gemini vectors cannot share the new model's store. Stop writers, back up the old DB and its WAL sidecars, then re-embed original text into a separate database. Do not relabel stored profiles; there is no automatic vector conversion.
- **Rust 1.95+** is now required. First local use downloads about 314 MB of weights plus the tokenizer; subsequent runs can use the cache offline.
- **Turso 0.8.3:** downstream applications using Turso directly should align versions to avoid incompatible types or duplicate native symbols.
- **Rust API:** replace matches on `EmbedError::Fastembed` with `EmbedError::Local`. Local provider/model/dimension constants have changed; use `embed_query` for manual retrieval queries.

[Full release notes and migration instructions](https://github.com/v1cc0/aimem/blob/v0.5.0/CHANGELOG.md).

## Workspace layout

```text
crates/
├── aimem-core/
├── aimem-cli/
└── aimem-bench/
```

## Highlights

- one local Turso DB file: `~/.aimem/aimem.db`
- file-backed stores use Turso multiprocess WAL coordination and may create `.db-wal` / `.db-tshm` sidecars
- hybrid keyword + vector retrieval
- CJK/Japanese keyword fallback for no-embedding search
- reproducible memory benchmarks
- project mining and conversation mining
- 4-layer wake-up memory stack
- multimodal content model
- local embedder by default
- opt-in remote Gemini embedding
- MCP integration for agent tooling
- private Codex coding-experience tools over the local AiMem DB
- no Python runtime in this repository

## Embedding modes

### Local

- `LocalEmbedder`
- runs [`onnx-community/embeddinggemma-2-ONNX`](https://huggingface.co/onnx-community/embeddinggemma-2-ONNX) through ONNX Runtime using Q8 text weights and normalized `768d` vectors
- downloads about 314 MB of weights plus the tokenizer to the Hugging Face cache on first use (`HF_HOME` / `HF_HUB_CACHE` supported); works offline once cached
- embeds text only, preserving text extraction from multimodal inputs; truncates at 8,192 tokens
- `embed` / `embed_one` add the document prefix; `embed_query` adds the retrieval query prefix, which `Searcher` uses automatically
- default recommendation
- keeps embedding generation local

### Remote

- `Gemini2Embedder`
- explicit opt-in
- sends only data you explicitly provide

Important safety boundary:

- URI-only multimodal parts are **not** automatically read from local disk and uploaded.
- Remote embedding requires explicit text, data URI, or raw bytes.

## Store compatibility guard

AiMem records embedding profile metadata inside the store and rejects mixed stores.

That means writes and semantic queries are checked against:

- provider
- model
- dimension

Legacy MiniLM `384d` vectors cannot be mixed with the new local `768d` vectors. Local EmbeddingGemma 2 and remote Gemini also cannot share a store even though both produce `768d` vectors. To migrate, rebuild a separate database from the original text; existing databases are never converted or deleted automatically.

For attachment-style ingestion, AiMem can now batch a caller-supplied set of
stable-ID drawers through `MemoryStack::file_drawers_with_ids(...)`. That lets
downstream apps group one file's summary + chunk drawers into one embedding call
and skip already-filed IDs before embedding on retries.

## Install

Building from source requires Rust 1.95 or newer.

Install the CLI and MCP server from this checkout.

```bash
cargo install --path crates/aimem-cli --locked
```

Library:

```bash
cargo add aimem-core
```

## Quick start

Create a tiny project config:

```yaml
# aimem.yaml
wing: demo_app
rooms:
  - name: backend
    description: backend code and docs
    keywords: [router, handler, database, rust]
  - name: decisions
    description: architecture and tradeoffs
    keywords: [decided, chose, tradeoff, because]
```

Mine a project into local memory:

```bash
aimem mine /path/to/project --no-embed
```

Query what was stored:

```bash
aimem status
aimem search "why did we choose Turso?"
aimem wake-up
```

For remote embedding:

```bash
export GEMINI_API_KEY=...
aimem search "why did we choose Turso?" --gemini-key "$GEMINI_API_KEY"
```

## Minimal Rust example

```rust
use aimem_core::prelude::*;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let db = AimemDb::open("./aimem.db").await?;

    let drawer = Drawer::new(
        "drawer_demo_001",
        "demo_app",
        "backend",
        "We chose Turso so storage and retrieval stay local.",
        "example",
    )
    .with_source_file("DECISIONS.md");

    db.insert_drawer(&drawer, None).await?;

    let hits = Searcher::keyword_only(db)
        .keyword_search("Turso", Some("demo_app"), None, 5)
        .await?;

    println!("hits = {}", hits.len());
    Ok(())
}
```

## CLI

```bash
aimem status
aimem wake-up
aimem search "hybrid search"
aimem mine /path/to/project --no-embed
```

Useful notes:

- `aimem status` shows the current embedding profile stored in the DB.
- `aimem search` and `aimem mine` can use `--gemini-key` or `GEMINI_API_KEY` for opt-in remote embedding.
- `aimem search` uses hybrid keyword + vector ranking when an embedder is available.
- project mining expects an `aimem.yaml` file in the target project root.

## MCP

```bash
aimem --mcp
```

For MCP clients, set the command to `aimem` and the arguments to `["--mcp"]` in place of the old `aimem-mcp` command. Set `--db-path /path/to/aimem.db` to choose a database explicitly. Existing `AIMEM_DB_PATH` settings still work.

Current tools:

- `aimem_status`
- `aimem_list_wings`
- `aimem_list_rooms`
- `aimem_get_taxonomy`
- `aimem_get_aaak_spec`
- `aimem_search`
- `aimem_check_duplicate`
- `aimem_add_drawer`
- `aimem_delete_drawer`
- `codex_record_repo`
- `codex_record_experience`
- `codex_record_command`
- `codex_record_round_summary`
- `codex_delete_experience`
- `codex_search_experience`
- `codex_context`

`aimem_status` also reports the current embedding profile.

The `codex_*` tools are private, local coding-experience tools for Codex-style agents. They store edited repo profiles, compact reusable experience cards, and task-focused context in the same AiMem DB. `codex_record_repo` only performs conservative detection around the explicit `repo_path`: repo root, known manifests, likely test commands, and `.git` HEAD/origin. `codex_record_command` stores verification/diagnostic commands; `codex_record_round_summary` stores handoff summaries with changed files, commands, and next steps. `codex_context` ranks relevant cards with same-repo, incident, same-language, and keyword-overlap boosts. Experience cards use a stable repo/kind/problem/solution fingerprint for duplicate detection: exact replays are skipped, while changed command results or changed round summaries become new evidence cards. `codex_delete_experience` removes a private Codex card by drawer ID. They are deliberately explicit: no filesystem crawler, no automatic transcript ingestion, and no secret harvesting.

- Private Codex MCP smoke test: [`docs/private-codex-mcp-smoke-test.md`](https://github.com/v1cc0/aimem/blob/main/docs/private-codex-mcp-smoke-test.md)

## Config

Default local paths:

- database: `~/.aimem/aimem.db`
- identity: `~/.aimem/identity.txt`

Environment overrides:

- `AIMEM_DB_PATH`
- `AIMEM_IDENTITY_PATH`
- `GEMINI_API_KEY`

## Repository

- repo: `https://github.com/v1cc0/aimem`
- license: MIT
- Inspired by https://github.com/milla-jovovich/mempalace
- Issues are welcome. AI-generated PRs may be ignored.
