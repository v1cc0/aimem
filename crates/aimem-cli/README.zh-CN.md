# aimem-cli

[English](https://github.com/v1cc0/aimem/blob/v0.5.2/crates/aimem-cli/README.md) | **简体中文** | [日本語](https://github.com/v1cc0/aimem/blob/v0.5.2/crates/aimem-cli/README.ja.md)

`aimem` 提供 AiMem 本地记忆数据库的命令行工具，以及通过标准输入输出通信的 MCP 服务。

## 安装

构建需要 Rust 1.95 或更新版本。

```bash
cargo install aimem-cli --version 0.5.2 --locked
```

## 使用命令行工具

导入项目之前，在项目根目录创建 `aimem.yaml`，并在其中填写 `wing` 名称。加上 `--no-embed` 可只导入文本。[项目配置示例](https://github.com/v1cc0/aimem/blob/v0.5.2/README.zh-CN.md#快速开始)

```bash
aimem mine /path/to/project --no-embed
aimem mine /path/to/exports --mode convos --no-embed
aimem status
aimem search "Turso"
aimem wake-up
```

向量模型可用时，搜索会合并关键词和向量匹配结果。首次加载本地模型会下载约 314 MB 权重及分词器。用命令行导入或搜索时，可设置 `GEMINI_API_KEY` 或传入 `--gemini-key` 来使用 Gemini。

## 连接 MCP 客户端

运行 `aimem --mcp` 启动服务。如果客户端原来使用 `aimem-mcp`，请按以下示例更新命令和参数。

```json
{
  "command": "aimem",
  "args": ["--mcp"]
}
```

命令行和 MCP 服务共用数据库，默认路径是 `~/.aimem/aimem.db`。可通过 `AIMEM_DB_PATH` 或 `--db-path /path/to/aimem.db` 指定其他文件。[完整 MCP 配置和工具列表](https://github.com/v1cc0/aimem/blob/v0.5.2/README.zh-CN.md#mcp)

## 升级

0.5.2 把 MCP 服务合进了 `aimem`，并使用包含全文搜索编译修复的 Turso `0.9.0-pre.9`。从使用 MiniLM 的版本升级时，请备份旧数据库及 WAL 附属文件，再将原始文本导入独立数据库，由当前模型生成向量。[0.5.0 迁移说明](https://github.com/v1cc0/aimem/blob/v0.5.0/CHANGELOG.md)
