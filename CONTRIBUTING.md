# Contributing to aimem

## Development

```bash
git clone https://github.com/v1cc0/aimem.git
cd aimem
cargo build
cargo test
```

The default workspace build is Plain. Use `cargo build --release --features rag` for ONNX and Gemini support. Run `cargo test --workspace --features rag` to include model tests.

## Workspace

- `crates/aimem-core` — reusable Rust library
- `crates/aimem-cli` — `aimem` binary with CLI commands and the `--mcp` server
- `crates/aimem-bench` — benchmark runner

## Before opening a PR

```bash
cargo fmt
cargo test
cargo test -p aimem-core --test performance_smoke -- --ignored
```

## Local releases

Build release binaries locally, not in GitHub Actions. A tag alone does not publish a release.

1. Update the workspace version, `aimem-core` dependency, lockfile and `CHANGELOG.md`. Run the checks above, then commit. Build every archive from that same clean commit.
2. For each supported target, run `cargo build --release --locked -p aimem-cli --target <triple>` with the matching toolchain. Ship Plain by default; only a separate `--features rag` build requires ONNX Runtime. Package `aimem` (Windows: `aimem.exe`), `LICENSE`, required runtime libraries and their notices as `aimem-<tag>-<triple>.tar.gz` (Windows: `.zip`). For Linux tarballs, use `--owner=0 --group=0 --numeric-owner` with GNU tar. Do not substitute a GNU build for musl.
3. Extract each archive on a compatible clean system. Check `aimem --version`, `aimem --codes --db-path <temporary-file> status`, and Plain MCP. Check that Plain builds reject `--mcp --rag`. For a RAG build, verify local embeddings with system CA certificates installed, even with cached weights. Record the minimum runtime library versions. Generate `SHA256SUMS` for the tested archives.
4. After approval, push the commit and its verified tag. Create a draft with `gh release create <tag> --verify-tag --draft --notes-file <release-notes> <archives...> SHA256SUMS`. Use the matching changelog entry for the notes. Download the draft assets into an empty directory and run `sha256sum -c SHA256SUMS` before publishing with `gh release edit <tag> --draft=false`.
5. For crates.io, publish `aimem-core` first. Once the new version resolves from the registry, verify and publish `aimem-cli`. Do not publish `aimem-bench`.

## Principles

- local-first
- reproducible behavior
- minimal dependencies
- exact storage before summarization
- keep CLI/MCP logic thin and push reusable behavior into `aimem-core`
