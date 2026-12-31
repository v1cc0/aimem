# AiMem

[English](README.md) | **简体中文** | [日本語](README.ja.md)

[![crates.io: aimem-core](https://img.shields.io/crates/v/aimem-core)](https://crates.io/crates/aimem-core)
[![crates.io: aimem-cli](https://img.shields.io/crates/v/aimem-cli)](https://crates.io/crates/aimem-cli)

AiMem 为 AI 助手提供可搜索的本地记忆。它用 Turso 数据库存储项目笔记、对话和知识图谱。你可以在终端运行 `aimem`，让 MCP 客户端启动它，也可以在 Rust 应用中使用 `aimem-core` 库。

## 安装

从 [26.1231-1 发布页](https://github.com/v1cc0/aimem/releases/tag/v26.1231-1)下载 Linux Plain 版压缩包：**x86_64 GNU** 版的 glibc 要求见发布说明；**aarch64 musl** 版为静态链接。解压后，将 `aimem` 放入 `PATH` 中的目录。

也可以使用 Rust 1.95 或更新版本从 crates.io 安装默认的 Plain 版 CLI。Plain 版不需要模型依赖：

```bash
cargo install aimem-cli --version 26.1231.1 --locked
```

如需本地 ONNX 和 Gemini 支持，安装时启用 `rag` feature：

```bash
cargo install aimem-cli --version 26.1231.1 --locked --features rag
```

如需从源码安装 Plain 版，请在仓库根目录运行 `cargo install --locked --path crates/aimem-cli`。

### Pi 扩展（`pi-aimem`）

npm 包只安装 Pi 扩展，不包含 `aimem` 命令行工具。需要 Git 和 Pi（已用 Pi 1.12.0 测试，该版本需要 Node.js 22.19.0 或更新版本）。

**安装或更新前请阅读：** 除非当前 Pi 配置已关闭 AiMem，加载扩展就会自动启用。Pi 可以不经逐条确认，把已验证的简短项目经验写入本地库；AiMem 默认归档之后的新 Git 提交，包括有限长度的提交消息、路径和文本补丁。从当前提交建立基线，不回填旧历史。Pi 还可以查询项目记忆，并回查当前会话分支中有限长度的历史文字和工具证据。取回的内容可能发给你选择的模型服务商。过滤器可能漏掉凭据、私有代码和个人信息。如果不能接受这些内容被存储或发送，请勿在该配置中加载扩展。AiMem 不会自动导入旧会话，也不会重跑命令。 Jev 二次检查默认关闭。主动启用后，通过本地检查的简短候选经验卡会先发给你配置的分类端点，再决定是否保存。

可选的[项目会话历史](docs/coding-agent-memory.md#portable-session-history)默认关闭。开启后，经过过滤的用户和助手文本会保存在本地 Codes 数据库中，可浏览或导出；它不是完整会话备份。

1. 先安装上面的 Plain 版 CLI，确认 `aimem --help` 列出了 `--codes` 和 `session`。
2. **安装 Pi 扩展。** 只选一种方式。如果之前通过 `~/.pi/agent/extensions/aimem-memory.ts` 符号链接安装过，请先移除该链接。
   - **从 npm 安装（推荐）：** `pi install npm:pi-aimem`
   - **从源码安装，在检出副本的根目录运行：** `pi install .`

   在一个 Git 仓库中重启 Pi，运行 `/aimem status` 检查安装。
   用 `/aimem off` 停止当前 Pi 实例的 AiMem 辅助和数据库访问，用 `/aimem on` 恢复。关闭不会删除数据，也不会撤回已发给模型的内容。[Pi 命令与 Git 归档设置](docs/coding-agent-memory.md#pi-slash-commands-no-model-required)。

   **新数据库仍可能是空的。** Agent 找到可复用经验才会保存；首次建立 Git 基线不写入归档记录。Git 归档从当前基线开始，不会回填更早的提交。

## 快速开始

在要导入的项目根目录保存以下配置，文件名为 `aimem.yaml`。项目中需要有可导入的文本，例如一份说明为什么选用 Turso 的笔记。

```yaml
wing: demo_app
rooms:
  - name: backend
    description: Backend code and design decisions
    keywords: [router, database, turso]
```

导入项目并搜索。加上 `--no-embed` 后，导入只建立文本索引，省去下载模型的步骤。

```bash
aimem mine /path/to/project --no-embed
aimem status
aimem search "Turso"
aimem wake-up
```

`aimem status` 显示数据库路径、记录数量和向量模型配置。`aimem wake-up` 输出身份信息和记忆摘要。导入对话记录时，运行 `aimem mine /path/to/exports --mode convos --no-embed`。

## MCP

**MCP 兼容性提示：自 0.5.5 起，`aimem --mcp` 默认使用 plain 模式。如果从更早的版本升级，并希望保留关键词与本地向量混合搜索，请运行 `aimem --mcp --rag`。**

要显式指定 plain 模式，运行 `aimem --mcp --plain`。如果客户端使用 `mcpServers` 配置，以下条目会通过标准输入输出启动 MCP 服务，使用默认的 plain 模式。

```json
{
  "mcpServers": {
    "aimem": {
      "command": "aimem",
      "args": ["--mcp"]
    }
  }
}
```

要显式指定 plain 模式，将 `"args"` 设为 `["--mcp", "--plain"]`；要切换到 RAG 模式，则设为 `["--mcp", "--rag"]`。

plain 模式使用关键词搜索，只检查文本完全相同的重复项。它不会下载或加载向量模型，也不会运行推理或生成新向量。两种模式共用同一个本地记忆宫殿数据库，已有向量会保留。首次使用 RAG 模式时，可能需要下载本地模型。在 plain 模式下新增的记录仍可在 RAG 模式下通过关键词找到，切换模式不会自动为这些记录生成向量。默认构建中，单独运行 `aimem mine` 和 `aimem search` 使用 Plain 模式。Cargo 的 `rag` feature 会启用本地 ONNX 和 Gemini 依赖；MCP 二进制仍默认使用 Plain，需传入 `--mcp --rag` 才会启用 RAG。

如果客户端仍在启动 `aimem-mcp`，请把命令改为 `aimem`，并使用上面的参数数组之一。可以继续使用原来的数据库路径。要显式指定数据库，可在参数数组中加入 `"--db-path", "/path/to/aimem.db"`，也可以设置 `AIMEM_DB_PATH`。

### 工具

- `aimem_status`, `aimem_list_wings`, `aimem_list_rooms`, `aimem_get_taxonomy`, `aimem_get_aaak_spec`
- `aimem_search`, `aimem_check_duplicate`, `aimem_add_drawer`, `aimem_delete_drawer`
- `code_record_repo`, `code_record_experience`, `code_record_command`, `code_record_round_summary`, `code_search_experience`, `code_context`, `code_delete_experience`

`code_*` 工具用于存取你主动提交的仓库笔记、测试结果和开发经验。在两种 MCP 模式下，经验检索都只用关键词。`code_record_repo` 可以查看指定仓库内已知的项目清单文件和 Git 元数据。[MCP 冒烟测试](docs/private-code-mcp-smoke-test.md)

## 搜索和向量模型

- **启用时使用本地向量模型。** 本地语义搜索使用 [EmbeddingGemma 2 ONNX Q8](https://huggingface.co/onnx-community/embeddinggemma-2-ONNX)，生成归一化的 768 维向量。首次使用会下载约 314 MB 的模型权重及分词器，之后可使用缓存离线运行。本地模型处理文本，最多保留 8,192 个词元。
- **支持关键词搜索。** 只导入文本的记录也能搜索。向量模型可用时，命令行搜索和 RAG 模式下的 MCP 搜索会合并关键词与向量结果。关键词回退支持中文和日文。
- **可选远程向量模型。** 运行 `aimem mine` 或 `aimem search` 时，可以设置 `GEMINI_API_KEY` 或传入 `--gemini-key` 来使用 Gemini。Rust 接口支持将显式传入的文本、数据 URI 和原始字节交给远程模型。单独传入文件 URI 不会上传文件。

## 配置

| 配置项 | 默认值或用途 |
| --- | --- |
| `AIMEM_DB_PATH` | 数据库路径，默认为 `~/.aimem/aimem.db`。Turso 可能在同一目录创建 `.db-wal` 和 `.db-tshm` 文件。 |
| `AIMEM_IDENTITY_PATH` | 身份信息文件，默认为 `~/.aimem/identity.txt`。 |
| `GEMINI_API_KEY` | 为命令行导入和搜索启用远程向量模型。 |
| `HF_HOME`、`HF_HUB_CACHE` | 设置 Hugging Face 模型缓存的位置。 |

## 升级到 0.6.0

- 从 0.5.5 升级不需要迁移数据库结构。按 Wing 或 Room 限定范围的搜索现在会保留全文搜索排名。[0.6.0 发布说明](https://github.com/v1cc0/aimem/releases/tag/v0.6.0)
- AiMem 使用 Turso `0.9.0-pre.10`，其中包含全文索引的编译修复。如果你的 Rust 应用也直接依赖 Turso，请统一依赖版本。
- 从使用 MiniLM 的版本升级时，请先停止写入并备份数据库及其 WAL 附属文件，再将原始文本导入一个独立数据库，以生成 EmbeddingGemma 2 向量。每个数据库使用一组固定的向量服务、模型和维度。[0.5.0 迁移说明](https://github.com/v1cc0/aimem/blob/v0.5.0/CHANGELOG.md)

## Rust 库

```bash
cargo add aimem-core@26.1231.1 anyhow
cargo add tokio --features macros,rt-multi-thread
```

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
    );

    db.insert_drawer(&drawer, None).await?;
    let hits = Searcher::keyword_only(db)
        .keyword_search("Turso", Some("demo_app"), None, 5)
        .await?;
    println!("hits = {}", hits.len());
    Ok(())
}
```

库还支持混合搜索、知识图谱，以及通过 `MemoryStack::file_drawers_with_ids` 批量保存相关记录。[库使用指南](crates/aimem-core/README.zh-CN.md) · [CLI 使用指南](crates/aimem-cli/README.zh-CN.md) · [基准测试](benchmarks/BENCHMARKS.md)

## 许可证

MIT。项目受 [MemPalace](https://github.com/milla-jovovich/mempalace) 启发。欢迎提交 Issue。AI 生成的 PR 可能会被忽略。
