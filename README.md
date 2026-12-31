# AiMem

**English** | [简体中文](README.zh-CN.md) | [日本語](README.ja.md)

[![crates.io: aimem-core](https://img.shields.io/crates/v/aimem-core)](https://crates.io/crates/aimem-core)
[![crates.io: aimem-cli](https://img.shields.io/crates/v/aimem-cli)](https://crates.io/crates/aimem-cli)

AiMem gives AI agents local, searchable memory. It stores project notes, conversations, and knowledge graphs in a Turso database. Use the `aimem` command from your terminal or as an MCP server, or embed the `aimem-core` Rust library in your app.

## Install

Download a Linux Plain archive from the [26.1231-1 release](https://github.com/v1cc0/aimem/releases/tag/v26.1231-1): **x86_64 GNU** requires the glibc version listed in the release notes; **aarch64 musl** is statically linked. Extract the archive and put `aimem` in a directory on your `PATH`.

Or install the default Plain CLI from crates.io with Rust 1.95 or newer. Plain has no model dependencies:

```bash
cargo install aimem-cli --version 26.1231.1 --locked
```

For local ONNX and Gemini support, install with the `rag` feature:

```bash
cargo install aimem-cli --version 26.1231.1 --locked --features rag
```

To install Plain from source, run `cargo install --locked --path crates/aimem-cli` from the repository root.

### Pi extension (`pi-aimem`)

The npm package installs only the Pi extension, not the `aimem` CLI. You need Git and Pi (tested with Pi 1.12.0, which requires Node.js 22.19.0 or newer).

**Before installing or updating:** Unless the Pi profile is already off, loading AiMem enables it automatically. Pi can save a short, verified project lesson to the local database without asking, and AiMem archives new Git commits by default, including bounded messages, paths, and text patches. It starts from the current commit, not the old history. Pi can also search project memory and recall bounded text and tool evidence from the active session branch. Retrieved excerpts can reach your selected model provider. Filtering can miss credentials, private code, and personal data. Do not load the extension in a profile where this storage or sharing is unacceptable. AiMem does not automatically import old sessions or rerun commands. The optional Jev check is off by default. If you enable it, short candidate experience cards that pass local checks are sent to the configured classifier before they can be saved.

Optional [project session history](docs/coding-agent-memory.md#portable-session-history) is off by default. If enabled, it stores filtered user and assistant text locally in a Codes database for browsing or export. This is not a complete session backup.

1. Install the Plain CLI above first. Confirm `aimem --help` lists `--codes` and `session`.
2. **Install the Pi extension.** Use one method only; if you previously installed via a symlink at `~/.pi/agent/extensions/aimem-memory.ts`, remove it first.
   - **From npm (recommended):** `pi install npm:pi-aimem`
   - **From the root of this source checkout:** `pi install .`

   Restart Pi in a Git repository and run `/aimem status` to check the setup.
   Use `/aimem off` to stop AiMem assistance and its local database access in this Pi instance; use `/aimem on` to resume. This does not erase data or recall content already sent to a model. [Pi commands and Git archiving](docs/coding-agent-memory.md#pi-slash-commands-no-model-required).

   **A new database can still be empty.** AiMem saves a lesson only when the agent identifies a reusable one, and the initial Git baseline adds no records. Git archiving starts from the current baseline and never backfills older commits.

## Quick start

Save this as `aimem.yaml` in the project you want to index. Put some text in that project, for example a note about why you chose Turso.

```yaml
wing: demo_app
rooms:
  - name: backend
    description: Backend code and design decisions
    keywords: [router, database, turso]
```

Import and search the project. Use `--no-embed` to index text without downloading a model during import.

```bash
aimem mine /path/to/project --no-embed
aimem status
aimem search "Turso"
aimem wake-up
```

`aimem status` shows the database path, record counts, and embedding profile. `aimem wake-up` prints the identity and memory summary. To import conversation exports, use `aimem mine /path/to/exports --mode convos --no-embed`.

## MCP

**MCP compatibility: `aimem --mcp` has defaulted to plain mode since 0.5.5. If you are upgrading from an earlier release and want to keep hybrid search (keywords + local vectors), run `aimem --mcp --rag`.**

To select plain mode explicitly, run `aimem --mcp --plain`. For clients that use an `mcpServers` configuration, this entry starts the stdio server in the default plain mode.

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

To select plain mode explicitly, set `"args": ["--mcp", "--plain"]`. To switch to RAG, set `"args": ["--mcp", "--rag"]`.

Plain mode uses keyword search and checks for exact text duplicates. It does not download or load an embedding model, run inference, or create new vectors. Both modes use the same local palace database and keep existing vectors. RAG mode may download the local model on first use. Records added in plain mode remain keyword-searchable in RAG mode, but switching modes does not generate vectors for them. Standalone `aimem mine` and `aimem search` use Plain mode in the default build. The `rag` Cargo feature enables local ONNX and Gemini dependencies; the MCP binary still starts in Plain mode and needs `--mcp --rag` to use RAG.

If your client still launches `aimem-mcp`, change the command to `aimem` and use one of the argument arrays above. Keep your existing database path. To choose a database explicitly, add `"--db-path", "/path/to/aimem.db"` to the argument array or set `AIMEM_DB_PATH`.

### Tools

- `aimem_status`, `aimem_list_wings`, `aimem_list_rooms`, `aimem_get_taxonomy`, `aimem_get_aaak_spec`
- `aimem_search`, `aimem_check_duplicate`, `aimem_add_drawer`, `aimem_delete_drawer`
- `code_record_repo`, `code_record_experience`, `code_record_command`, `code_record_round_summary`, `code_search_experience`, `code_context`, `code_delete_experience`

The `code_*` tools store and retrieve records you submit explicitly, such as repository notes, test results, and lessons learned. Experience lookup uses keywords only, regardless of MCP mode. `code_record_repo` can inspect known manifests and Git metadata for the supplied repository. [MCP smoke test](docs/private-code-mcp-smoke-test.md)

## Search and embeddings

- **Local embeddings when enabled.** Local semantic search uses [EmbeddingGemma 2 ONNX Q8](https://huggingface.co/onnx-community/embeddinggemma-2-ONNX) to generate normalized 768-dimensional vectors. The first use downloads about 314 MB of model weights plus the tokenizer. Later runs can use the cache offline. Local inference processes text with a limit of 8,192 tokens.
- **Keyword search.** Text-only records are searchable. CLI search and MCP in RAG mode combine keyword and vector results when an embedding model is available. Keyword fallback supports Chinese and Japanese.
- **Optional remote embedding.** For `aimem mine` and `aimem search`, set `GEMINI_API_KEY` or pass `--gemini-key` to use Gemini. The Rust API accepts text, data URIs, and raw bytes for remote embedding. Supplying a file URI alone does not upload the file.

## Configuration

| Setting | Default or purpose |
| --- | --- |
| `AIMEM_DB_PATH` | Database location. Defaults to `~/.aimem/aimem.db`. Turso may create `.db-wal` and `.db-tshm` alongside it. |
| `AIMEM_IDENTITY_PATH` | Identity text. Defaults to `~/.aimem/identity.txt`. |
| `GEMINI_API_KEY` | Enables remote embedding for CLI import and search. |
| `HF_HOME`, `HF_HUB_CACHE` | Set the Hugging Face model cache location. |

## Upgrade to 0.6.0

- No database schema migration is needed from 0.5.5. Searches scoped by Wing or Room now retain full-text ranking. [0.6.0 release notes](https://github.com/v1cc0/aimem/releases/tag/v0.6.0)
- AiMem uses Turso `0.9.0-pre.10` for the upstream full-text search build fix. If your Rust application also uses Turso directly, align the dependency versions.
- If you are upgrading from a release that used MiniLM, stop active writers and back up the database with its WAL sidecars. Re-import the original text into a separate database to generate EmbeddingGemma 2 vectors. Each database uses one embedding provider, model, and dimension. [0.5.0 migration notes](https://github.com/v1cc0/aimem/blob/v0.5.0/CHANGELOG.md)

## Rust library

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

The library also supports hybrid search, knowledge graphs, and storing related records in one batch with `MemoryStack::file_drawers_with_ids`. [Library guide](crates/aimem-core/README.md) · [CLI guide](crates/aimem-cli/README.md) · [Benchmarks](benchmarks/BENCHMARKS.md)

## License

MIT. Inspired by [MemPalace](https://github.com/milla-jovovich/mempalace). Issues are welcome. AI-generated pull requests may be ignored.
