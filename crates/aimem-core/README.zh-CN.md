# aimem-core

**语言 / Language / 言語：** [English](https://github.com/v1cc0/aimem/blob/v26.1231-1/crates/aimem-core/README.md) | 简体中文 | [日本語](https://github.com/v1cc0/aimem/blob/v26.1231-1/crates/aimem-core/README.ja.md)

`aimem-core` 是 AiMem 的 Rust 核心库。

- 用 Turso 数据库存储记忆，并通过 WAL 协调多进程访问。
- 导入项目文件和对话，结合关键词与向量搜索。关键词回退支持中文和日文。
- 提供记忆分层、知识图谱和多模态内容类型。
- 检查向量服务、模型和维度，防止混用不兼容的向量。

## 0.6.0 版本

按 Wing 或 Room 限定范围的搜索现在会保留全文搜索排名。AiMem 仍使用 Turso `0.9.0-pre.10`。如果你的应用也直接依赖 Turso，请使用相同版本。命令行工具和 MCP 服务由 `aimem-cli` 提供。[0.6.0 发布说明](https://github.com/v1cc0/aimem/releases/tag/v0.6.0)

### 从 MiniLM 迁移

EmbeddingGemma 2 ONNX Q8 使用 768 维向量。迁移 MiniLM 数据库时，请先停止写入并备份数据库和 WAL 附属文件，再将原始文本导入另一个数据库来生成新向量。每个数据库使用一组固定的向量服务、模型和维度。

如果代码匹配 `EmbedError::Fastembed`，请改为 `EmbedError::Local`。手动生成检索向量时，请调用 `embed_query`。[0.5.0 迁移说明](https://github.com/v1cc0/aimem/blob/v0.5.0/CHANGELOG.md)

## 安装

需要 Rust 1.95 或更新版本。示例还会用到 Tokio 和 Anyhow。

按以下方式添加 Plain 版库。要运行后面的向量示例，还需执行 `cargo add aimem-core@26.1231.1 --features rag`。

```bash
cargo add aimem-core@26.1231.1 anyhow
cargo add tokio --features macros,rt-multi-thread
```

默认 crate 构建使用 Plain 模式，不包含 ONNX 或 Gemini 模型依赖。启用 `aimem-core` 的 `rag` feature 后，才能使用 `LocalEmbedder` 或 `Gemini2Embedder`。

## 导入 API

优先使用：

```rust
use aimem_core::prelude::*;
```

或者 crate 根导出：

```rust
use aimem_core::{AimemDb, Drawer, LocalEmbedder, MemoryStack, Miner, Searcher};
```

## 核心概念

- **Store** — 一个 AiMem DB
- **Wing** — 项目 / 领域
- **Room** — 主题
- **Drawer** — 一段记忆切片
- **ContentPart** — drawer 内的多模态部件
- **L0/L1/L2/L3** — identity、essential story、recall、deep search

## 向量模型

### 本地模型

`LocalEmbedder` 用 ONNX Runtime 运行 Q8 文本模型，生成归一化的 768 维向量。首次运行会下载约 314 MB 的权重和分词器。可用 `HF_HOME` 或 `HF_HUB_CACHE` 指定缓存位置，下载完毕后可离线运行。[EmbeddingGemma 2 ONNX](https://huggingface.co/onnx-community/embeddinggemma-2-ONNX)

本地模型最多处理 8,192 个词元。遇到多模态输入时，只处理其中的文本。`embed` 和 `embed_one` 添加文档前缀，`embed_query` 添加查询前缀。`Searcher` 会自动调用查询接口。

### 远程模型

显式使用 `Gemini2Embedder` 时，它会发送调用方提供的文本、数据 URI 或原始字节。仅传入本地文件 URI 不会上传文件。

## 数据库兼容性

`aimem-core` 会记录向量服务、模型和维度，并在写入向量和执行语义查询时校验这些信息。MiniLM、本地 EmbeddingGemma 2 和远程 Gemini 各用一个独立数据库。切换模型时，从原始文本重新导入并生成向量。

## 创建和保存记录

```rust,no_run
use aimem_core::prelude::*;

let drawer = Drawer::new("id", "wing", "room", "content", "agent")
    .with_source_file("README.md")
    .with_chunk_index(3);
```

通过 `MemoryStack` 按固定 ID 保存记录。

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

也可以一次保存一组已有固定 ID 的记录，例如同一个附件的摘要和正文片段。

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

AiMem 会在 embedding 之前先检查稳定 ID 是否已存在，因此同一批次重试时，
不会再为已经入库的 drawer 额外消耗一次远程 embedding 调用。

多模态 drawer：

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

## 混合搜索示例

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

## 直接保存文本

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

## 注意事项

- `AimemDb::open()` 会自动建表。
- 文件型 `AimemDb::open()` 会启用 Turso multiprocess WAL 协调，DB 文件旁边可能出现 `.db-wal` / `.db-tshm` sidecar。
- `Miner::new(db, None)` / `ConvoMiner::new(db, None)` 适合 text-only 落库。
- 没有 embedding 的 drawer 依然能参与关键词 / fallback 搜索。
- `AimemDb::embedding_profile()` 可查看当前 store profile。
