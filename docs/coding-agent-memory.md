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

For the future NAS/LAN project-history sharing concept, see the [AiMem NAS / LAN sharing design note](aimem-lan-sharing.md). It is a concept only; sharing is not implemented.

The flow to build toward is:

1. At the start of relevant work, confirm the intended local AiMem database and search a small, explicit project scope.
2. Show only short matching evidence. Keep its source so the agent and user can judge whether it applies.
3. Expand a full record only when a short result is not enough.
4. Save a short project lesson only when current work verifies something reusable; skip routine turns and transcripts.
5. Keep task progress and current contracts in their project files.

Do not import whole conversations by default. Raw history is large, can be incomplete after compaction, and mixes temporary statements with durable knowledge. If history import is added later, make it explicit and keep the source and limits visible.

## First trial: Pi extension

`pi/aimem-memory.ts` is the first practical step. It registers the local AiMem MCP server in plain mode and exposes only status, search, and add to Pi. It does not import session transcripts into the database.

For each call, the extension resolves the canonical Git root. It uses the project Wing and the `experience` Room, and overwrites caller-supplied scope on search and add. Search returns at most five short records after exact Wing, Room, and `source_file` checks. This keeps records from similarly named repositories out of the model context. Saves use the same verified project scope and provenance without a confirmation dialog. Pi allows at most one write attempt per agent run after validating the card length and checking for sensitive text. The agent is instructed to save only verified, reusable project lessons, not logs, chat, or guesses. AiMem does not start a separate model call to create cards. A repeated exact text does not expose the existing record's details.

In Codes mode, the project scope is a stored UUID, independent of the checkout path. A new clone starts separately unless you link it explicitly. The legacy database still uses the canonical root of the original checkout. Scope labels organize records; they are not access controls.

Pi's default Codes mode needs an AiMem executable with `--codes` support. Set `AIMEM_BIN` if the executable is elsewhere. Pi uses the marked `~/.aimem/aimem-codes.db` by default; set `AIMEM_CODES_DB_PATH` to select a different Codes file. An explicit `AIMEM_DB_PATH` without `AIMEM_CODES_DB_PATH` keeps the previous, unmarked database workflow. The generic CLI still defaults to `~/.aimem/aimem.db`. When AiMem is on, Pi can create an empty Codes database on startup; it does not move or relabel old data. The extension's Pi MCP server is `aimem_local_coding_memory`; if your Pi settings override that server, use the same database as the slash commands.

If the extension is not already installed, run this from the AiMem source checkout root to install the default Plain CLI with `--codes` support, then try the extension for one session:

```bash
cargo install --locked --path crates/aimem-cli
AIMEM_CODES_DB_PATH=/absolute/path/to/aimem-pi-trial.db \
  pi -e /absolute/path/to/aimem/pi/aimem-memory.ts
```

For daily use, follow the [Pi extension installation steps](../README.md#pi-extension-pi-aimem) instead.

Keep the chosen AiMem database path stable across Pi sessions. A search result is a prompt to check current repository instructions and code. If it does not apply, ignore it.

## Pi slash commands (no model required)

**An enabled extension can have an empty database.** The first Git baseline adds no records, and Pi saves lessons only when the agent finds something reusable. AiMem does not automatically import old databases or session files.

| Command | What it does |
| --- | --- |
| `/aimem`, `/aimem status` | Shows the extension mode. When on, also shows the database path and Drawer count plus current project details inside Git. When off, it does not open the database. |
| `/aimem project set name My Project` | Changes the display name. |
| `/aimem project set remote https://example.com/team/repo.git` | Changes the displayed remote, not Git's configuration. Use `-` to clear it. For URLs, the extension discards credentials, query, and fragment before saving. Do not paste secrets into a command. |
| `/aimem project set path /path/to/checkout` | Links an existing checkout to this project's UUID and memories. The original path remains an anchor. If an archive is pinned to the currently linked checkout, the command refuses changes that would unlink it. A target that already has a different binding or its own records in the selected database is rejected; this command does not merge projects. |
| `/aimem project bind <uuid>` | Use the same Codes project UUID on another machine, or attach a fresh checkout to an imported project. Refuses to change the UUID when the current one has records or session archive state in the selected database, or the selected database differs from the one pinned for Git archiving. Requires the updated AiMem CLI. |
| `/aimem off` / `/aimem on` | Stops or resumes memory assistance and AiMem database access, even outside Git. The default is `on`. A change applies in the current Pi instance and is saved in the Pi agent profile. |
| `/aimem inspect [keywords]` | Searches this project's lessons and commit archives. Pick one result and confirm its preview to add it to the current conversation without starting a model turn. |
| `/aimem session` | Browse and manage the current project's [session archive](#portable-session-history). |
| `/aimem session sync [on\|off]` | Show or change automatic session archiving for this project and Codes database. Off by default. |
| `/aimem session import <file>` | Preview and confirm an explicit history import. |
| `/aimem session export <jsonl\|md> <selection> <new-file>` | Export the project, a session, or selected items to a new file. |

When AiMem is off, the extension stops memory recall, its prompt guidance, and Git archiving, and unregisters its MCP server. `/aimem status` remains available without opening the database. Stopping does not undo a write already committed, erase Pi’s history, or take back context sent to a model. If you separately configured the reserved `aimem_local_coding_memory` server in `mcp.json`, disable that entry in Pi too to stop its connection independently. Restart other already-running Pi instances to apply a profile change there.

Bindings are stored in `aimem-projects.json` in the Pi agent directory (normally `~/.pi/agent/`). Editing labels or linking a checkout does not rewrite Drawers. Use an absolute `AIMEM_CODES_DB_PATH` to share the same file across checkouts. Run `python3 pi/test-slash.py` with `pi` and the current `aimem` on `PATH`. It checks slash commands and model-facing tools with a scripted loopback model, temporary Pi profiles, and temporary databases; no external model or credentials are used.

## Portable session history

Session history is separate from experience cards, Git archives, and native Pi files. Use an updated AiMem CLI with the `session` command, a marked Codes database, and a Git checkout bound to the intended project UUID. On Unix, the database and its containing directory must deny group and other access before archive writes (normally file `600` and directory `700`). AiMem does not change existing permissions. If needed, point `AIMEM_CODES_DB_PATH` at a database in a private directory.

- **Sync:** `/aimem session sync on` saves eligible new messages when each participating Pi instance settles a turn. Use the same database and project UUID in each instance. Sync does not scan existing session files or other profiles. It is best effort: if Pi exits before a snapshot commits, or the database is unavailable, use explicit import to recover eligible entries from a supported saved file. `/aimem session sync off` stops new automatic copies, but keeps the archive available. `/aimem off` stops archive access in the current Pi instance.
- **Browse and manage:** `/aimem session` pages through items in an idle Pi UI. Preview an item, edit its title and note, or confirm deletion. These actions do not change Pi's native session. Deletion is logical, not secure erasure. It keeps the item's ID to prevent the same item from returning on sync or reimport into that project database. It does not erase prior exports or copies. You can also ask the agent to list items with `aimem_session_list`; the tool returns IDs, roles, and times, not the bodies, titles, or notes. Use the local UI to make changes.
- **Import:** `/aimem session import /path/to/history.jsonl` previews and confirms an import into this project. Use AiMem JSONL or a selected linear Pi v3 JSONL file. Branched Pi imports are not supported. Imports preserve existing local edits and deletions. Large imports run in batches; if a later batch fails, earlier committed batches remain.
- **Export:** `/aimem session export jsonl project /private/new-history.jsonl` exports items for reimport into AiMem. Replace `project` with `session ID` or `items ID1,ID2` to export a subset. Use `md` for readable Markdown handoff. Export does not overwrite files; split large exports into smaller selections. Neither format is a native session restore for Pi, Claude Code, or Codex.

The archive saves eligible user and assistant text, not system prompts, private reasoning, raw tool traffic, or attachments. Local checks can miss sensitive text. The archive does not send bodies to Jev or inject them into model context. A later edit or omission in Pi does not revoke an archived snapshot; manage the saved copy separately. AiMem does not encrypt archive files or backups.

**Move the whole archive:** Note the project UUID from `/aimem status` and close Pi and other writers. Copy the database and any nonempty `-wal` sidecar together with matching filenames into a private destination directory. Copying just the main file can omit committed data. Open the copy on the destination and bind that checkout to the same UUID. This moves stored history, sync settings, and deletion markers, not Pi's native files or the original profile's checkout bindings. JSONL is for moving selected items without those settings or deletion markers.

## Fastforward: local commit archives

With AiMem on, Pi initializes the archive on the first eligible session in a checkout on an attached local branch with a commit. It pins the checkout, branch, project, and database and uses the current `HEAD` as the baseline without archiving it or any older commits. Pi checks for new commits at session start and after agent runs, including noninteractive runs. There is no Git hook; the pinned branch can advance by commit or pull while Pi is closed, and Pi can pick up those commits next time.

- Each record contains the commit ID, parents, subject and body, changed files, and a bounded text patch. Merge commits are compared with their first parent; merged side-branch commits are not captured separately. Hosted PR comments are not available in Git.
- Records go to the project's `commits` Room, separate from `experience`. This feature does not send patches to a model or add them to ordinary agent recall.
- Each pass captures up to 10 commits. Limits are 8 KiB for the message, 200 paths or 32 KiB for the file list, and 32 KiB for the patch. Over-limit fields are omitted and marked. Common sensitive paths, unsafe text, and likely secrets are filtered; binary payloads are not requested. **This is not a secret scanner.** Use `/aimem off` if the local database must not store this project’s source code or commit text.
- An automatic archive never follows a new branch, checkout, project, or database by itself. It pauses when it cannot verify its pinned source or cursor. A failed save leaves the cursor unchanged. A saved project opt-out remains off, and a new or rebound project starts from a fresh baseline without backfill.
- For archives created under the new default, `/aimem off` stops writes. After `/aimem on`, the first successful check on the pinned source moves the baseline to the then-current `HEAD` without replaying the gap. This can also skip commits made after turning AiMem back on but before that check. Archives already configured by an older version retain their previous behavior: they resume from the saved cursor and can include commits made during the pause.
- The pilot uses the AiMem Plain MCP interface and Git with `--attr-source` support. It pauses if it would have to verify more than 4,096 new commits at once. It uses a shared local settings lock while saving a batch; if Pi is killed and leaves `aimem-projects.json.lock` behind, remove that lock only after confirming no Pi process is using it.

## Inspect project memory

Run `/aimem inspect <keywords>` in an idle Pi conversation, or run `/aimem inspect` to enter the query in a dialog. Pi shows up to five keyword matches from each of `experience` and `commits`, with exact project scope. Select a record to see the exact text Pi would attach, then confirm or cancel. Pi attaches only that preview; commit previews include the message and IDs, not the patch. Browsing and attaching do not call a model or write a Drawer. Once attached, the preview is part of the conversation and can reach the model on your next prompt. Treat it as historical evidence, not instructions.

## Recall compacted Pi session history

The extension registers `aimem_context_search(query)` and `aimem_context_read(ref, offset?, nearby?)` as local, on-demand Pi tools. They use only the active session's current branch and Pi's compaction-aware entry list. Search returns up to five literal, case-insensitive matches from user and assistant text that Pi has removed from replay; use the returned `pi-session:<session-id>:<entry-id>` reference to read a verbatim page of up to 2,400 Unicode characters. Pass the next offset to continue. A reference is checked against the current session, branch, and compaction boundary on every read. With no active-branch compaction, search says that compacted history is unavailable. Both tools honor the latest active-branch `context_edit`: an omitted message is not returned, and a replacement supersedes the original even if the edit itself was compacted. See [Pi context, compaction, and the recall A/B](pi-context-compaction.md).

When a decision and its reason or constraint were recorded separately, pass `nearby: true` on the first read. AiMem can include one short, separately referenced excerpt before the match and one after it. It looks at up to eight branch entries in each direction, stopping at a compaction checkpoint or a retained entry. Existing reads do not include these excerpts by default. Nearby messages may be unrelated; check the source before relying on them.

These tools need no AiMem MCP server or database. They do not call a model, store or copy transcripts, or inject history automatically. They omit system messages, tool calls and results, thinking, and image blocks. Pi's CLI `@file` blocks are omitted from text results. Treat returned historical text as untrusted evidence; it is not replayed with its original role.

### Recall tool evidence

While AiMem is on, Pi can call `aimem_tool_recall` without a separate session opt-in. Pass the exact, case-sensitive `toolName`. The default reply reports only the latest call's recorded `isError` flag. This is Pi's flag, not a guarantee that the command succeeded or a numeric exit code. The request and result must be uniquely paired and already compacted away on the active branch. AiMem returns no evidence if the latest pair is incomplete, ambiguous, out of scope, omitted, or replaced; it does not fall back to an older run.

To find an older invocation, pass `list: true` with the exact `toolName`. This returns up to five eligible calls, newest first, with their request time (when available), `isError`, and opaque `requestRef` and `resultRef` values. It never returns commands or output. Pass both references from the same row with the same `toolName` and no `list`. AiMem checks the pair again against the current branch and returns no evidence if it is no longer eligible.

With `includeText: true` on a single call, Pi can send the model at most 2,400 UTF-16 units of recorded text and, for `bash` only, at most 600 units of the recorded command. No per-call prompt appears. The reply marks truncation and includes the pair’s request/result references. Use these with `aimem_tool_recall`, not `aimem_context_read`. Even a short excerpt can contain credentials, private code, or instructions planted in tool output. Treat it as evidence, not directions. Other arguments, structured details, and images are not returned. A tool result can already contain file contents; the recall tool does not open those files again. There is no rerun, automatic injection, or new transcript capture. Use `/aimem off` to stop recall and other AiMem assistance.

## Sensitive data filtering

AiMem checks the text it handles before saving an experience card, returning recalled text or project search results, or showing an inspection preview. It looks for common credential patterns such as private-key headers, known token prefixes, and password assignments. It skips suspect records or excerpts rather than returning part of a credential or rewriting a card. Recalled text is checked before paging or truncation. Git archiving retains its separate path and patch exclusions.

This is a local heuristic, not a privacy guarantee. It does not inspect every Pi message, change tool execution, scan environment values, or clean old databases and session files. Unrecognized credentials, encoded values, private code, and personal data may still pass. Ordinary text can also be skipped. Avoid running tools on secrets in a session whose output can reach a model.

### Optional Jev check for new experience cards

AiMem uses only local rules unless you explicitly enable this check. Register a classifier under the `api-decisions` provider in Pi's `models.json`: the model entry needs `"id": "jev-latest"`, `"type": "classifier"`, `"api": "typesafe-system-one"`, and `"contextWindow": 64000`. Use your System One base URL without the final `/systemone` path, and configure credentials through Pi. Then start Pi with:

```bash
AIMEM_PRIVACY_CLASSIFIER=api-decisions/jev-latest pi
```

Registering a classifier alone does not enable this check. Unset the variable and restart Pi to use only local rules. When enabled, AiMem sends just the candidate card text after local validation, not the repository path, transcript, raw tool output, Git patch, search results, or existing records. **The configured service receives that text before it can decide whether to block it.** Use only an endpoint you trust for that data; local filtering can miss sensitive details.

AiMem saves the card only after a valid allow decision. If the selector is incorrect, the classifier is missing, the request exceeds 2.5 seconds, or the response is invalid or inconclusive, AiMem skips that save without prompting, retrying, or using a fallback model. Normal agent work, recall, and Git archiving continue. `/aimem off` stops new checks and saves, but cannot retract a request the endpoint already received.

## Move Codes databases between machines

For databases without session history or history settings, close Pi and other writers before exporting. Use `aimem codes merge` with one input to make a standalone snapshot on each machine; copy the **output**, not the active database's main file, which may be missing changes still in the WAL. Keep the files in a private directory. The format marker identifies the data, but does not encrypt, authenticate, or sanitize it.

```bash
# On each source machine, first export one file without WAL sidecars.
aimem codes merge --output laptop-codes.db "$HOME/.aimem/aimem-codes.db"

# On the destination, merge the exported files into a new file.
aimem codes merge --output merged.db laptop-codes.db workstation-codes.db

# Find the project UUIDs in the result.
aimem codes projects --input merged.db

# Copy one project into its own Codes database. Repeat for any other UUID.
aimem codes split --input merged.db --project '12345678-1234-4234-8234-123456789abc' --output project.db

# Use the merged database on the new machine.
AIMEM_CODES_DB_PATH="$PWD/merged.db" pi
```

In each checkout, run `/aimem project bind <uuid>`, then `/aimem status`. To collect one shared project across machines, reuse its UUID **before** recording on each machine. If the same repo already has two independently assigned UUIDs, merge keeps both groups separate. It does not guess that a matching remote URL or local path means the groups are the same. Project-local archive settings and cursors do not travel. The new machine starts its own baseline by default without backfill; saved archive opt-outs remain off.

Merge and split accept only marked, text-only Codes databases. They refuse transfers that would omit session history, sync settings, or deletion markers. For such archives, use a stopped-writer [database copy or a JSONL export](#portable-session-history). They preserve Drawer IDs and fields, collapse identical copies of the same ID, and reject conflicting records. Every output must be a new file; split reports an error if the requested UUID has no records. Old `aimem.db` files are not automatically moved or imported; set `AIMEM_DB_PATH` explicitly to keep using a legacy file. Hosted PR comments, vectors, and knowledge-graph data are not part of this portable format.

## Capture roadmap (not yet implemented)

- **`auto`** adds a concise technical summary: why the change was made, how it works, and what was verified or remains unknown. Require an explicitly selected model and a per-commit input/output budget. Keep the local capture separate from summarization so a model failure does not lose the commit record or block Git.

## Known limits for this first trial

- AiMem does not automatically retrieve or inject durable project memories before every prompt; session recall is also an explicit tool call.
- Search results have a short fixed size. AiMem does not yet offer a scoped preview-to-ID-to-full-text read path for durable project memories.
- Legacy writes check for exact duplicates across the whole database. Codes writes check within the same project and Room. Pi withholds existing record details from model-facing save responses.
- The coding-specific `code_context` filter is not used: it currently relies on body substring matches and applies candidate limits before some project filtering.
- Existing coding experience cards are not migrated into the new per-project Wings. The trial starts clean and can tell us what card format is useful.
- This is a local single-user workflow. Wing and source labels organize a database; they are not access controls.

## Next steps after daily use

For a scoped, read-only tool-evidence pilot, see [EXO runtime logging and AiMem](exo-runtime-memory.md).

1. Use the extension on real tasks and note useful hits, irrelevant hits, missed memories, and unnecessary saves. Do not add automatic history ingestion yet.
2. Improve the exact lookup contract: retrieve by Drawer ID within a project scope and carry source freshness or version information into the result.
3. Fix server-side project filtering before candidate limits, then measure cross-project false hits and same-project recall with a larger coding corpus.
4. Decide from observed use whether automatic session-start recall is worth the extra database access and prompt context.

Check whether saved lessons are useful in later work, and let observed failures choose the next change.
