# aimem-cli

**English** | [简体中文](https://github.com/v1cc0/aimem/blob/v0.5.2/crates/aimem-cli/README.zh-CN.md) | [日本語](https://github.com/v1cc0/aimem/blob/v0.5.2/crates/aimem-cli/README.ja.md)

The `aimem` binary provides command-line tools and a stdio MCP server for AiMem's local memory database.

## Install

Build with Rust 1.95 or newer.

```bash
cargo install aimem-cli --version 0.5.2 --locked
```

## Use the CLI

Create an `aimem.yaml` with a `wing` name in the root of each project you want to import. Use `--no-embed` for text-only import. [Project configuration example](https://github.com/v1cc0/aimem/blob/v0.5.2/README.md#quick-start)

```bash
aimem mine /path/to/project --no-embed
aimem mine /path/to/exports --mode convos --no-embed
aimem status
aimem search "Turso"
aimem wake-up
```

Search combines keyword and vector matches when the embedding model is available. The first local model load downloads about 314 MB of weights plus a tokenizer. To opt in to Gemini for CLI import or search, set `GEMINI_API_KEY` or pass `--gemini-key`.

## Connect an MCP client

Run `aimem --mcp` for stdio. If your client used `aimem-mcp`, replace its command and add the argument shown below.

```json
{
  "command": "aimem",
  "args": ["--mcp"]
}
```

CLI and MCP use the same database, `~/.aimem/aimem.db` by default. Set `AIMEM_DB_PATH` or pass `--db-path /path/to/aimem.db` to use a different file. [Full MCP configuration and tool list](https://github.com/v1cc0/aimem/blob/v0.5.2/README.md#mcp)

## Upgrade

Version 0.5.2 ships the MCP server in the `aimem` binary and uses Turso `0.9.0-pre.9` for its full-text search build fix. To upgrade from MiniLM, back up the old database and WAL sidecars, then import the original text into a separate database for the current model. [0.5.0 migration notes](https://github.com/v1cc0/aimem/blob/v0.5.0/CHANGELOG.md)
