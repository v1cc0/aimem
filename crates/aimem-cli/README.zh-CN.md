# aimem-cli

[English](https://github.com/v1cc0/aimem/blob/v26.1231-1/crates/aimem-cli/README.md) | **简体中文** | [日本語](https://github.com/v1cc0/aimem/blob/v26.1231-1/crates/aimem-cli/README.ja.md)

`aimem` 提供 AiMem 本地记忆数据库的命令行工具，以及通过标准输入输出通信的 MCP 服务。

## 安装

使用 Rust 1.95 或更新版本从 crates.io 安装默认的 Plain 版：

```bash
cargo install aimem-cli --version 26.1231.1 --locked
```

如需本地 ONNX 和 Gemini 支持，安装时启用 `rag` feature：

```bash
cargo install aimem-cli --version 26.1231.1 --locked --features rag
```

如需从源码安装 Plain 版，请在仓库根目录运行 `cargo install --locked --path crates/aimem-cli`。

## 使用命令行工具

导入项目之前，在项目根目录创建 `aimem.yaml`，并在其中填写 `wing` 名称。加上 `--no-embed` 可只导入文本。[项目配置示例](https://github.com/v1cc0/aimem/blob/v26.1231-1/README.zh-CN.md#快速开始)

```bash
aimem mine /path/to/project --no-embed
aimem mine /path/to/exports --mode convos --no-embed
aimem status
aimem search "Turso"
aimem wake-up
```

默认构建中，单独运行 `aimem mine` 和 `aimem search` 使用 Plain 模式。启用 `rag` feature 可加入本地 ONNX 和 Gemini 向量依赖；MCP 服务仍默认使用 Plain，需传入 `--mcp --rag` 才会启用 RAG。

## 连接 MCP 客户端

**MCP 兼容性提示：自 0.5.5 起，`aimem --mcp` 默认使用 plain 模式。如果从更早的版本升级，并希望保留关键词与本地向量混合搜索，请运行 `aimem --mcp --rag`。**

要显式指定 plain 模式，运行 `aimem --mcp --plain`。客户端可以用以下条目通过标准输入输出启动服务，使用默认的 plain 模式。如果客户端仍在启动 `aimem-mcp`，请按示例将命令改为 `aimem`。

```json
{
  "command": "aimem",
  "args": ["--mcp"]
}
```

要显式指定 plain 模式，将 `"args"` 设为 `["--mcp", "--plain"]`；要切换到 RAG 模式，则设为 `["--mcp", "--rag"]`。

plain 模式使用关键词搜索，只检查文本完全相同的重复项。它不会下载或加载向量模型，也不会运行推理或生成新向量。两种模式共用同一个本地记忆宫殿数据库，已有向量会保留。首次使用 RAG 模式时，可能需要下载本地模型。在 plain 模式下新增的记录仍可在 RAG 模式下通过关键词找到，切换模式不会自动为这些记录生成向量。默认构建中，单独运行 `aimem mine` 和 `aimem search` 使用 Plain 模式。`rag` feature 会启用本地 ONNX 和 Gemini 依赖；MCP 服务仍默认使用 Plain，需传入 `--mcp --rag` 才会启用 RAG。

命令行和 MCP 服务共用数据库，默认路径是 `~/.aimem/aimem.db`。可通过 `AIMEM_DB_PATH` 或 `--db-path /path/to/aimem.db` 指定其他文件。[MCP 工具列表（26.1231.1）](https://github.com/v1cc0/aimem/blob/v26.1231-1/README.zh-CN.md#mcp)

## 升级

0.6.0 修复了按 Wing 或 Room 限定范围时的全文搜索排名。从 0.5.5 升级不需要迁移数据库结构。从使用 MiniLM 的版本升级时，请备份旧数据库及 WAL 附属文件，再将原始文本导入独立数据库，由当前模型生成向量。[0.5.0 迁移说明](https://github.com/v1cc0/aimem/blob/v0.5.0/CHANGELOG.md)
