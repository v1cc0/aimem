# Coding-agent memory: lessons from mini-trellis

This note records the design comparison and the first AiMem trial. It separates current behavior from later ideas so the trial can produce evidence before AiMem grows more features.

## What mini-trellis does

mini-trellis keeps four kinds of information in different places:

- **Current project rules** live in short Markdown specs and research notes under `.trellis`. These files say what the project believes now.
- **Task state** stays in its original plan, including scope, evidence, checks, and next actions.
- **Session journals** capture dated work that is useful for a handoff or later search. They are optional and are not the main home for durable rules.
- **Original conversations** stay in each coding agent's native session store. Adapters normalize host formats only when history search is requested.

At session start, mini-trellis gives the agent a small map: journal path, project indexes, current task cues, and retrieval instructions. The agent opens a known document, or uses bounded `mem recall` and expands a cited reference with `mem read`. Project Markdown is the default source; native conversation history is an explicit source. References carry source fingerprints, so a changed document is reported as stale. Missing, unreadable, or incomplete sources produce warnings.

Writing follows a separate rule. A confirmed reusable decision goes into the document that owns it. A contract change updates a spec. Ordinary lookup does not create a note. Old notes can point to successors, and the journal recorder validates its structure and handles concurrent writes carefully.

Useful implementation evidence in mini-trellis:

- `.trellis` memory layers: `packages/cli/src/templates/markdown/spec/guides/mini-memory.md.txt`
- session-start navigation and recall rules: `packages/cli/src/templates/shared-hooks/session-start.py`
- explicit save policy: `packages/cli/src/templates/common/commands/remember.md`
- native history adapters: `packages/core/src/mem/platforms.ts` and `packages/core/src/mem/adapters/`
- bounded document discovery and source references: `packages/core/src/mem/docs.ts` and `packages/core/src/mem/recall.ts`

## What AiMem should take from it

AiMem should provide searchable, durable experience. The repository should remain the source of current instructions and code. A past card is evidence to check, not a rule that overrides current files.

The flow to build toward is:

1. At the start of relevant work, confirm the intended local AiMem database and search a small, explicit project scope.
2. Show only short matching evidence. Keep its source so the agent and user can judge whether it applies.
3. Expand a full record only when a short result is not enough.
4. At the end, save a compact lesson only after the user asks and confirms the exact text.
5. Keep task progress and current contracts in their project files.

Do not import whole conversations by default. Raw history is large, can be incomplete after compaction, and mixes temporary statements with durable knowledge. If history import is added later, make it explicit and keep the source and limits visible.

## First trial: Pi extension

`pi/aimem-memory.ts` is the first practical step. It registers the local AiMem MCP server in plain mode and exposes only status, search, and add to Pi. It does not read or import session transcripts.

For each call, the extension resolves the canonical Git root. It makes a stable private Wing from a SHA-256 digest of that root, uses the `experience` Room, and overwrites caller-supplied scope on search and add. Search returns at most five short records after exact Wing, Room, and `source_file` checks. This keeps records from similarly named repositories out of the model context. Saves use the same scope and provenance and require an interactive confirmation that shows the database path, repository, and exact text. A repeated exact text does not expose the existing record's details.

The Wing is derived from the canonical absolute Git root. Moving or cloning the repository to another path creates a separate memory scope by design. This is organization, not access control: the database remains a local user store.

The extension requires `aimem` on `PATH`. Set `AIMEM_BIN` if the executable is elsewhere. It uses AiMem's normal database selection: `AIMEM_DB_PATH`, `~/.aimem/config.json`, then `~/.aimem/aimem.db`. On the first use, call `aimem_status` and check `db_path` and `mode` before searching. Starting the MCP server opens its selected database, so a missing database may be created at startup. Set `AIMEM_DB_PATH` before starting Pi if the trial should use a dedicated file. The Pi server name is `aimem_local_coding_memory`; a Pi MCP configuration with the same name takes precedence and should be checked if this extension reports an unexpected database.

Try it for one session without a global install:

```bash
cargo install --path /absolute/path/to/aimem --locked
AIMEM_DB_PATH=/absolute/path/to/aimem-pi-trial.db \
  pi -e /absolute/path/to/aimem/pi/aimem-memory.ts
```

For daily use, create a symlink in `~/.pi/agent/extensions/`:

```bash
mkdir -p ~/.pi/agent/extensions
ln -s /absolute/path/to/aimem/pi/aimem-memory.ts ~/.pi/agent/extensions/aimem-memory.ts
```

Keep the chosen AiMem database path stable across Pi sessions. A search result is a prompt to check current repository instructions and code. If it does not apply, ignore it.

## Known limits for this first trial

- Pi asks the model to search at the start of relevant work; it does not automatically retrieve and inject memory before every prompt.
- Search results have a short fixed size. AiMem does not yet offer a scoped preview-to-ID-to-full-text read path.
- AiMem's general duplicate check is database-wide. The extension withholds details of a duplicate, but it can decline a save because identical text exists in another project.
- The coding-specific `codex_context` filter is not used: it currently relies on body substring matches and applies candidate limits before some project filtering.
- Existing `codex_*` cards are not migrated into the new per-project Wings. The trial starts clean and can tell us what card format is useful.
- This is a local single-user workflow. Wing and source labels organize a database; they are not access controls.

## Next steps after daily use

1. Use the extension on real tasks and note useful hits, irrelevant hits, missed memories, and save prompts that interrupt work. Do not add automatic history ingestion yet.
2. Improve the exact lookup contract: retrieve by Drawer ID within a project scope and carry source freshness or version information into the result.
3. Fix server-side project filtering before candidate limits, then measure cross-project false hits and same-project recall with a larger coding corpus.
4. Decide from observed use whether automatic session-start recall is worth the extra database access and prompt context.

The first milestone is simple: use it every day, save only confirmed lessons, and let observed failures choose the next change.
