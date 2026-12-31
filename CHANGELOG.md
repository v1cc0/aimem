# Changelog

All notable changes to this project will be documented in this file.

## [Unreleased]

## [26.1231-1] - 2026-12-31

Cargo and npm package version: `26.1231.1`. The Pi extension still requires a separate AiMem CLI installation.

### Breaking changes

- Removed `/aimem mode`, `tool-recall`, `capture`, and `sync` commands and aliases. Use `/aimem on` and `/aimem off` for the master switch. Existing Git archive opt-outs are respected; `/aimem session sync` controls only session snapshots.
- The Pi extension now saves eligible project lessons and archives new Git commits without a per-save prompt while enabled. The Git archive starts at the current commit without backfill. Review the storage and sharing notice before upgrading, or use `/aimem off` to stop AiMem in the current Pi instance.
- Pi's Codes project binding and portable session history require the updated CLI. Codes merge and split now refuse transfers that would omit session data, sync state, or deletion markers. Use a stopped-writer database copy for the whole archive or JSONL export for selected items.

### Added

- Portable project session history in the Codes database: opt-in sync for new filtered user and assistant text, local browse/metadata edits/deletion, explicit JSONL import, and JSONL/Markdown export. The archive is not a native session backup and is not automatically added to model context.
- Bounded recall of eligible compacted tool evidence, with exact request/result references. Local sensitive-text checks apply before AiMem recalls or stores suspect content.
- Optional Jev second check for candidate experience cards. It is off by default and sends only cards that pass local screening to the configured classifier when enabled.
- [NAS and LAN sharing design note](docs/aimem-lan-sharing.md). Discovery, server deployment, and network sharing are not included in this release.

## [26.1229-1] - 2026-12-29

- **Breaking (`pi-aimem`):** `/aimem mode [on|off]` is now the extension switch, defaulting to `on`. Use `/aimem capture on` or `/aimem capture off` in place of the old `mode fastforward` and `mode selected` commands. Existing archive approvals and cursors are kept.
- Added optional nearby excerpts to compacted-session reads so agents can inspect adjacent rationale or constraints by explicit request. Search results, default reads, and Pi's native compaction are unchanged.
- Compacted session recall respects active-branch context edits: omitted text stays out of search and read; replacement text supersedes the original.
- Clarified that AiMem mode enables tools but does not populate a fresh database, import old data, or enable Git capture; confirmed memory saves are explicit.

## [26.1228-1] - 2026-12-28

First npm release of `pi-aimem` (`26.1228.1`). This release is for the Pi extension only.

- Install with `pi install npm:pi-aimem`.
- Project memory requires a separate AiMem 0.6.5 CLI installation with `--codes` support. The npm package does not include the CLI.
- The extension supports recall of compacted Pi sessions.

## [0.6.5] - 2026-12-27

This is the final SemVer release. Subsequent releases use calendar versioning.

### Install

- **Linux x86-64** (glibc 2.34+): `aimem-v0.6.5-x86_64-unknown-linux-gnu.tar.gz`.
- **Linux ARM64** (static musl): `aimem-v0.6.5-aarch64-unknown-linux-musl.tar.gz`. Tested under QEMU, not on native ARM hardware.
- Both archives contain the Plain CLI and MCP server. Download the matching archive and `SHA256SUMS` from [GitHub Releases](https://github.com/v1cc0/aimem/releases/tag/v0.6.5). Run `sha256sum --check --ignore-missing SHA256SUMS` in the download directory, extract the verified archive and put `aimem` on your `PATH`. Check `aimem --version`.
- **Cargo** (Rust 1.95+): `cargo install aimem-cli --version 0.6.5 --locked`. Append `--features rag` for model support.

### Breaking changes

- **Plain is now the default build.** The CLI mines text and searches by keyword without a model. To keep ONNX or Gemini embeddings, build with `cargo build --release --features rag` or enable the `rag` feature on `aimem-core`. Even with this feature, MCP starts in Plain mode unless you pass `--mcp --rag`. Existing database files and vectors need no migration.
- Renamed the seven coding-experience MCP tools from `codex_*` to `code_*`, keeping the suffixes unchanged. Update direct tool calls and client allowlists; the old names are not aliases. Arguments, results, and stored records are unchanged, so no database migration is needed.

### Added

- Added `--codes` for portable Pi project memory and `aimem codes` commands to list projects, merge databases and split out a project.
- Added the `pi-aimem` package manifest for Pi project memory and compacted session recall. The extension uses a separate `aimem` executable; the default database requires `--codes` support.

## [0.6.0] - 2026-12-23

### BREAKING CHANGES — compatibility notice for upgrades from before 0.5.5

- **Plain is the MCP default, as of 0.5.5.** `aimem --mcp` searches by keyword and writes text without loading an embedding model or creating new vectors. To keep hybrid keyword and vector search, use `aimem --mcp --rag` (client args: `["--mcp", "--rag"]`).
- **No new public API breaks or database schema migrations in 0.6.0.** Both modes can use the same existing database and preserve stored vectors. Switching to RAG does not generate vectors for records written in Plain mode.

### Added

- Added a [repository skill for MCP clients](https://github.com/v1cc0/aimem/blob/v0.6.0/skill/SKILL.md) that covers setup, scoped recall, filing, and deletion.
- Added a [Plain vs. RAG MCP benchmark](https://github.com/v1cc0/aimem/blob/v0.6.0/benchmarks/mcp_modes.py) that compares retrieval quality and latency over stdio on the same fixture database. The [benchmark notes](https://github.com/v1cc0/aimem/blob/v0.6.0/benchmarks/BENCHMARKS.md) report the 0.6.0 rerun and compare it with 0.5.5.

### Fixed

- Fixed a Turso query-planning error that made searches scoped by Wing, Room, or both fall back from scored full-text search. Results retain their full-text ranking, and the result limit is applied after scope filtering.

## [0.5.5] - 2026-12-23

### Changed

- **MCP now defaults to plain mode.** `aimem --mcp` (or `aimem --mcp --plain`) searches by keyword and files text without loading an embedding model. To keep the previous hybrid keyword and vector search, use `aimem --mcp --rag`. Both modes use the same database and preserve existing vectors. Standalone CLI commands are unchanged.
- Updated Turso to `0.9.0-pre.10` with full-text search enabled. Applications that also depend on Turso directly should use the same version.
- Cleaned up Rust audit findings, including blocking filesystem calls on async paths and unnecessary copies.

### Fixed

- Project and conversation ingestion handles UTF-8 chunk boundaries and keeps all searchable text if an embedding batch has the wrong number of vectors.
- Knowledge graph writes preserve existing entity metadata and distinct date bounds. Queries return self-relationships only once. Palace navigation includes the fallback room without treating a shared room as a cross-wing tunnel.
- RAG-mode MCP can still file text if inference fails or the existing vector profile is incompatible, without hiding database errors.

## [0.5.2] - 2026-12-09

### Changed

- Install `aimem-cli` for both the CLI and the stdio MCP server. In existing MCP clients, replace command `aimem-mcp` with command `aimem` and args `["--mcp"]`. Keep your database path through `AIMEM_DB_PATH` or pass `--db-path` explicitly.
- Updated the English, Simplified Chinese, and Japanese READMEs with installation and MCP migration instructions.

### Fixed

- Updated Turso to `0.9.0-pre.9`, which includes the upstream fix for the full-text search build error on recent Rust toolchains. Applications that also depend on Turso should align their versions.

## [0.5.0] - 2026-10-25

### Breaking changes
- **Local embeddings use a new model and vector space.** fastembed / `all-MiniLM-L6-v2` (`384d`) is replaced by `onnx-community/embeddinggemma-2-ONNX` Q8 (`768d`, provider `onnx`). Existing MiniLM vectors cannot be reused or mixed with the new vectors. Remote Gemini `768d` vectors also remain a separate model profile.
- **Rebuild embeddings in a separate database from the original text.** Back up the old database and its WAL sidecars with all writers stopped. Do not change stored model metadata to bypass profile checks. AiMem does not convert or delete existing databases automatically.
- **Rust 1.95+ is required**, raised from 1.85 for the current inference/download dependency stack.
- **Public Rust API changes:** `EmbedError::Fastembed(anyhow::Error)` is now `EmbedError::Local(anyhow::Error)`; update explicit pattern matches. `LOCAL_EMBED_PROVIDER`, `LOCAL_EMBED_MODEL`, and `LOCAL_EMBED_DIMENSION` now identify the ONNX model and its 768-dimensional output.
- **Turso is now 0.8.3.** Downstream applications using Turso directly should align their Turso dependency with AiMem to avoid incompatible Rust types or duplicate native linker symbols from older Turso versions.

### Upgrade notes
- `LocalEmbedder::new()` remains available. First use downloads about 314 MB of Q8 weights plus the tokenizer into the Hugging Face cache; cached inference works offline.
- `embed` / `embed_one` embed documents; use `embed_query` for manual retrieval queries. `Searcher` applies the query prefix automatically. The new trait method has a default implementation for existing custom embedders.
- To rebuild project memory without touching the old database: `aimem --db-path ./aimem-0.5.db mine /path/to/project` (the project must contain `aimem.yaml`). Use the same new path for subsequent CLI queries and `AIMEM_DB_PATH` for the MCP server. Re-import other original sources separately; this command does not migrate every kind of stored record.

### Changed
- Upgraded Turso to `0.8.3` while retaining the FTS-enabled multiprocess WAL storage path.
- Removed fastembed and replaced MiniLM with the Q8 text model from `onnx-community/embeddinggemma-2-ONNX`, using ONNX Runtime directly. Local embeddings are now normalized 768-dimensional vectors with an 8,192-token limit and cached, revision-pinned model files.
- Added `Embedder::embed_query` with a backward-compatible default; local document/query prefixes follow the model's retrieval format, and `Searcher` uses the query path.
- Kept legacy MiniLM profile inference unchanged so old stores are rejected rather than relabeled. Rebuild a separate store to change embedding models.
- Raised the minimum Rust version to `1.95` for the current inference/download dependency stack.

## [0.4.0] - 2026-05-29

### Added
- Added private Codex MCP tools to `aimem-mcp`: `codex_record_repo`, `codex_record_experience`, `codex_search_experience`, and `codex_context`. These tools reuse the local AiMem DB for explicit repo profiles and compact coding-experience cards; `codex_record_repo` performs conservative detection around the explicit `repo_path`, but does not crawl the filesystem or ingest transcripts automatically.
- Added stable repo/kind/problem/solution fingerprints for `codex_record_experience` duplicate detection so timestamped card content does not create repeat records for the same lesson.
- Added deterministic `codex_context` ranking boosts for same-repo records, incidents, same-language records, and keyword overlap.
- Added `codex_record_command` and `codex_record_round_summary` so verification commands and coding-round handoffs become searchable Codex experience cards.
- Added `codex_delete_experience` as a narrow cleanup wrapper for deleting private Codex cards by drawer ID.
- Added `docs/private-codex-mcp-smoke-test.md` with a minimal JSON-RPC smoke test for record/search/context/delete flows.
- Verified the private Codex MCP smoke-test flow against the real stdio server and removed duplicate `details` rendering from command / round-summary cards.
- Documented and tested fingerprint semantics for command and round-summary cards: exact replays dedupe, but changed results / summaries create new evidence.
- Split private Codex MCP helper logic into `crates/aimem-mcp/src/codex.rs` to keep the stdio server entrypoint smaller.
- Extended the private Codex MCP smoke-test doc with a verified `jq` pipeline that extracts a drawer ID and deletes it through `codex_delete_experience`.

### Changed
- Upgraded the workspace Turso stack to stable `0.6.1` and enabled the explicit `fts` feature required by AiMem's Turso FTS index when `default-features = false`.

## [0.3.9] - 2026-04-26

### Added
- Added the non-published `aimem-bench` workspace crate with reproducible JSONL benchmark output and aggregate summary metrics.
- Added committed English / Chinese / Japanese micro fixtures for text memory retrieval and deterministic multimodal truth-text retrieval.
- Added benchmark reproduction commands in `benchmarks/BENCHMARKS.md` plus committed per-question result snapshots.

### Fixed
- Improved keyword-only search for Chinese and Japanese by adding a bounded Unicode/CJK/Kana n-gram fallback scorer when the Turso FTS path has no useful phrase hit.
- Improved hybrid ordering by letting keyword score strength affect the keyword-side RRF contribution, so weak lexical overlap no longer ranks the same as strong lexical evidence when semantic ranks are close.
- Kept Turso FTS/custom-index search on a normal connection instead of the `query_only` read connection, matching the current runtime behavior required by Turso's FTS index method.

### Benchmarks
- `tri_memory_micro`: keyword-only and hybrid both reproduce at `R@1=1.000`, `R@5=1.000`.
- `multimodal_truth_micro`: keyword-only and hybrid both reproduce at `R@1=1.000`, `R@5=1.000`.

## [0.3.8] - 2026-04-26

### Changed
- Upgraded the workspace Turso stack from `0.6.0-pre.18` to `0.6.0-pre.22`.
- File-backed `AimemDb::open(...)` now enables Turso's experimental multiprocess WAL coordination, creating a `.db-tshm` sidecar next to the database for cross-process WAL readers/writers.
- Kept the existing FTS-compatible regular write transaction path (`BEGIN IMMEDIATE`) instead of reintroducing MVCC / `BEGIN CONCURRENT`, because Turso custom index modules are still the constraint for AiMem hybrid search.

### Tests
- Added regression coverage proving a file-backed AiMem database creates the Turso `.db-tshm` sidecar on supported Unix targets.

## [0.3.7] - 2026-04-18

### Added
- Added `KeywordSearchResult` and `HybridSearchResult` so callers can inspect keyword-side and fused hybrid ranking signals instead of only raw vector similarity.
- Added `Searcher::keyword_search_scored(...)` and `Searcher::hybrid_search(...)` for Tantivy-backed keyword retrieval plus RRF fusion with vector search.

### Changed
- `AimemDb` now maintains a `drawers_fts` sidecar table and `USING fts(search_text)` index, and keeps that sidecar synchronized on migration, insert, and delete paths.
- `MemoryStack::search(...)`, `aimem search`, and `aimem-mcp` `aimem_search` now use hybrid retrieval instead of semantic-only-first behavior.
- Upgraded the workspace Turso stack from `0.6.0-pre.17` to `0.6.0-pre.18`.
- Switched local write transactions away from MVCC / `BEGIN CONCURRENT` to retried regular write transactions, because Turso custom index modules (FTS index method) are not supported together with MVCC in the current local runtime.

### Tests
- Added regression coverage for FTS sidecar backfill on reopen, hybrid RRF ranking, and FTS-side delete cleanup.

## [0.3.6] - 2026-04-14

### Changed
- Split `AimemDb` into explicit read and write paths internally: query-heavy search / graph / knowledge reads now use a query-only Turso connection, while writes use retried concurrent write transactions.
- Upgraded the workspace Turso stack from `0.6.0-pre.15` to `0.6.0-pre.17`.
- Added retry handling for `BEGIN CONCURRENT` startup contention, not just commit conflicts, which reduces brittle failures during short write bursts.
- Added structured Turso conflict observability (`aimem::db`) with operation label, retry count, elapsed time, and normalized conflict kind.

### Tests
- Added regression coverage for query-only read connections and Turso conflict-kind classification.

## [0.3.5] - 2026-04-14

### Added
- Added `DrawerFilingRequest` plus `MemoryStack::file_drawers_with_ids(...)` so callers can batch related stable-ID drawers into one embedding call while still preserving `source_file` / `chunk_index` metadata.
- Added `AimemDb::drawer_exists(...)` as a small but useful stable-ID existence probe for higher-level ingestion flows.

### Changed
- `MemoryStack::file_drawer_with_id(...)` now delegates to the new batched filing path, keeping the old API stable while reusing the same embedding / insert logic.
- Batched stable-ID filing checks for existing IDs before embedding, so retries and replays do not waste another remote embedding request on drawers that are already stored.

### Tests
- Added integration coverage proving batched stable-ID filing uses one embedding call for related drawers and skips existing IDs before embedding.

## [0.3.4] - 2026-04-12

### Added
- Added `MemoryStack::file_drawer_with_id(...)` so callers can file drawers with a stable caller-supplied ID instead of always using the timestamp-derived ID from `file_drawer(...)`.
- Added optional `source_file` and `chunk_index` metadata on that filing path, which is useful for attachment-style chunk ingestion from downstream apps.

### Changed
- Kept `MemoryStack::file_drawer(...)` backward compatible by delegating internally to the new stable-ID filing path.
- Added integration coverage proving stable-ID filing is idempotent and preserves drawer metadata.

## [0.3.3] - 2026-04-09

### Changed
- Added English / Simplified Chinese / Japanese README variants for the repository and all published crates.
- Added explicit language-switch links at the top of GitHub and crates.io-facing README content.
- Documented that GitHub / crates.io use README language links rather than native tabs.


## [0.3.2] - 2026-04-09

### Changed
- Refreshed top-level and crate READMEs to properly document the 0.3.x async embedding, multimodal content, embedding profile guard, helper APIs, CLI/MCP status output, and remote embedding safety boundaries.
- Updated examples and installation/usage sections so GitHub and crates.io docs reflect the actually shipped 0.3.x behavior.


## [0.3.1] - 2026-04-09

### Added
- Added async embedding support with `LocalEmbedder` and opt-in `Gemini2Embedder`.
- Added multimodal `ContentPart` support plus helper APIs like `Drawer::new(...)`, `Drawer::multimodal(...)`, and `MemoryStack::file_text(...)`.
- Added embedding store metadata/profile tracking (`provider` / `model` / `dimension`) and surfaced it in CLI/MCP status output.
- Added CI dependency auditing with `cargo audit`.

### Changed
- Updated mining, conversation import, search, MCP, examples, and docs to use the new async embedding flow.
- Tightened extractor heuristics and added multilingual regression coverage for a narrower, safer EN/ZH/CAN/JP rule subset.

### Fixed
- Prevented remote embedding from automatically reading local files from URI-only parts.
- Prevented mixed embedding stores by rejecting provider/model/dimension mismatches at write and query time.


## [0.2.1] - 2026-04-08

### Added
- Added `aimem_core::prelude::*` as a curated high-level import surface.
- Updated official examples and top-level docs to demonstrate the `prelude`-first integration path.

### Changed
- Tightened the recommended high-level integration surface from “root imports only” to “`prelude` or explicit root imports”.

## [0.2.0] - 2026-04-08

### Added
- README quick start with minimal CLI and Rust embedding examples.
- README architecture diagram for the core/cli/mcp split.

### Changed
- Renamed the public database handle from `PalaceDb` to `AimemDb`.
- Renamed `PalaceGraph` to `AimemGraph`.
- Removed legacy compatibility paths around `palace.db`, `AIMEM_PALACE_PATH`, and the CLI `--palace` flag.
- Explicit `rust-version = 1.85` for the 2024 edition workspace.
- Documented that `aimem_core::{...}` root re-exports are the preferred stable API surface.
- Tightened top-level README wording for a more production-facing project description.

## [0.1.0] - 2026-04-08

### Added
- Initial Rust workspace MVP with `aimem-core`, `aimem` CLI, and `aimem-mcp`.
- GitHub Actions CI plus tag-triggered GitHub release automation.

### Changed
- New default local database path is `~/.aimem/aimem.db`.

### Fixed
- Existing `~/.aimem/palace.db` is still auto-detected so older local installs keep working.
