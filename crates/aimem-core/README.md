# aimem-core

**Language / 语言 / 言語:** English | [简体中文](https://github.com/v1cc0/aimem/blob/v0.6.0/crates/aimem-core/README.zh-CN.md) | [日本語](https://github.com/v1cc0/aimem/blob/v0.6.0/crates/aimem-core/README.ja.md)

`aimem-core` is AiMem's Rust core library.

It provides:

- Turso-backed storage
- multiprocess WAL coordination for file-backed stores (`.db-tshm` sidecar)
- project mining and conversation import
- hybrid keyword + vector retrieval
- memory layers / wake-up context generation
- knowledge graph support
- embedding profile guards
- multimodal content primitives
- Unicode/CJK/Kana-aware keyword fallback for Chinese and Japanese retrieval
- reproducible text and deterministic multimodal truth benchmarks in the repository

## Version 0.6.0

Searches scoped by Wing or Room now retain full-text ranking. AiMem still uses Turso `0.9.0-pre.10`; if your application depends directly on Turso, use the same version. The CLI and stdio MCP server are available in `aimem-cli`. [0.6.0 release notes](https://github.com/v1cc0/aimem/releases/tag/v0.6.0)

### Upgrading from MiniLM

EmbeddingGemma 2 ONNX Q8 uses 768-dimensional vectors. To migrate a database created with MiniLM, stop active writers and back up the database and its WAL sidecars. Import the original text into a separate database before generating the new vectors. Each database uses one embedding provider, model, and dimension.

If your code matches `EmbedError::Fastembed`, switch to `EmbedError::Local`. Use `embed_query` when generating search vectors directly. [0.5.0 migration notes](https://github.com/v1cc0/aimem/blob/v0.5.0/CHANGELOG.md)

## Install

Use Rust 1.95 or newer. The examples also use Tokio and Anyhow.

After 0.6.5 is published, add the Plain library as follows. For the embedding examples below, also run `cargo add aimem-core@0.6.5 --features rag`.

```bash
cargo add aimem-core@0.6.5 anyhow
cargo add tokio --features macros,rt-multi-thread
```

The default crate build is Plain and does not include ONNX or Gemini model dependencies. Enable `aimem-core`'s `rag` feature to use `LocalEmbedder` or `Gemini2Embedder`.

## API imports

Prefer either:

```rust
use aimem_core::prelude::*;
```

or explicit root imports like:

```rust
use aimem_core::{AimemDb, Drawer, LocalEmbedder, MemoryStack, Miner, Searcher};
```

## Core concepts

- **Store** — one AiMem DB
- **Wing** — project or domain
- **Room** — topic inside a wing
- **Drawer** — one stored chunk
- **ContentPart** — multimodal part inside a drawer
- **L0/L1/L2/L3** — identity, essential story, recall, deep search

## Embedding modes

### Local

- `LocalEmbedder`
- runs [`onnx-community/embeddinggemma-2-ONNX`](https://huggingface.co/onnx-community/embeddinggemma-2-ONNX) through ONNX Runtime using Q8 text weights and normalized `768d` vectors
- downloads about 314 MB of weights plus the tokenizer to the Hugging Face cache on first use (`HF_HOME` / `HF_HUB_CACHE` supported); works offline once cached
- embeds text only, preserving text extraction from multimodal inputs; truncates at 8,192 tokens
- `embed` / `embed_one` add the document prefix; `embed_query` adds the retrieval query prefix, which `Searcher` uses automatically
- default recommendation
- embedding stays local

### Remote

- `Gemini2Embedder`
- explicit opt-in
- only explicit text / data URI / raw bytes are sent

URI-only multimedia parts are not automatically read from disk and uploaded.

## Store compatibility guard

`aimem-core` records embedding profile metadata and validates semantic writes and queries against:

- provider
- model
- dimension

Legacy MiniLM `384d` vectors cannot be mixed with the new local `768d` vectors. Local EmbeddingGemma 2 and remote Gemini also cannot share a store even though both produce `768d` vectors. To migrate, rebuild a separate database from the original text; existing databases are never converted or deleted automatically.

## Drawer helpers

```rust,no_run
use aimem_core::prelude::*;

let drawer = Drawer::new("id", "wing", "room", "content", "agent")
    .with_source_file("README.md")
    .with_chunk_index(3);
```

Stable-ID filing through `MemoryStack`:

```rust,no_run
use std::sync::Arc;
use aimem_core::prelude::*;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cfg = Config::load()?;
    let db = AimemDb::open(&cfg.db_path).await?;
    let embedder = Arc::new(LocalEmbedder::new()?);
    let stack = MemoryStack::new(db, embedder, &cfg);

    let inserted = stack
        .file_drawer_with_id(
            "attachment.chunk.001",
            "attachments",
            "user-123",
            "Attachment chunk body".to_string(),
            vec![ContentPart::text("Attachment chunk body")],
            Some("report.pdf"),
            1,
            "example",
        )
        .await?;

    println!("inserted={inserted}");
    Ok(())
}
```

When you already have a related set of stable-ID drawers (for example one
attachment summary plus chunk drawers), batch them in one call:

```rust,no_run
use std::sync::Arc;
use aimem_core::prelude::*;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cfg = Config::load()?;
    let db = AimemDb::open(&cfg.db_path).await?;
    let embedder = Arc::new(LocalEmbedder::new()?);
    let stack = MemoryStack::new(db, embedder, &cfg);

    let inserted = stack
        .file_drawers_with_ids(&[
            DrawerFilingRequest::new(
                "attachment.summary.001",
                "attachments",
                "user-123",
                "Attachment summary".to_string(),
                "example",
            )
            .with_parts(vec![ContentPart::text("Attachment summary")])
            .with_source_file("report.pdf"),
            DrawerFilingRequest::new(
                "attachment.chunk.001",
                "attachments",
                "user-123",
                "Attachment chunk 1".to_string(),
                "example",
            )
            .with_parts(vec![ContentPart::text("Attachment chunk 1")])
            .with_source_file("report.pdf")
            .with_chunk_index(1),
        ])
        .await?;

    println!("inserted={inserted:?}");
    Ok(())
}
```

AiMem checks existing stable IDs before embedding, so retrying the same batch
does not spend another remote embedding call on drawers that are already stored.

For multimodal drawers:

```rust,no_run
use aimem_core::prelude::*;

let drawer = Drawer::multimodal(
    "id",
    "wing",
    "room",
    "Look at this image",
    vec![ContentPart::text("Look at this image")],
    "agent",
);
```

## Hybrid search example

```rust,no_run
use std::sync::Arc;
use aimem_core::prelude::*;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let db = AimemDb::memory().await?;
    let embedder = Arc::new(LocalEmbedder::new()?);

    let content = "We moved the memory backend to Turso for local hybrid search.";
    let embedding = embedder.embed_one(content).await?;

    let drawer = Drawer::new("drawer_demo_001", "demo_app", "backend", content, "example");
    db.insert_drawer_with_profile(
        &drawer,
        Some(&embedding),
        embedder.provider_name(),
        embedder.model_name(),
    ).await?;

    let searcher = Searcher::new(db, embedder);
    let hits = searcher.hybrid_search("local memory database", Some("demo_app"), None, 5).await?;
    assert!(!hits.is_empty());
    Ok(())
}
```

## Filing text directly

```rust,no_run
use std::sync::Arc;
use aimem_core::prelude::*;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cfg = Config::load()?;
    let db = AimemDb::open(&cfg.db_path).await?;
    let embedder = Arc::new(LocalEmbedder::new()?);
    let stack = MemoryStack::new(db, embedder, &cfg);

    let id = stack.file_text("demo_app", "notes", "remember this", "example").await?;
    println!("{id}");
    Ok(())
}
```

## Notes

- `AimemDb::open()` bootstraps schema automatically.
- File-backed `AimemDb::open()` enables Turso multiprocess WAL coordination and may create `.db-wal` / `.db-tshm` sidecars beside the DB file.
- `Miner::new(db, None)` and `ConvoMiner::new(db, None)` work fine for text-only filing.
- drawers without embeddings still appear in keyword / fallback search.
- `AimemDb::embedding_profile()` reports the current store profile.
