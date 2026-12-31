import { createHash, randomUUID } from "node:crypto";
import { constants } from "node:fs";
import { link, open, realpath, rm } from "node:fs/promises";
import { basename, dirname, join, resolve } from "node:path";
import type { ExtensionCommandContext, SessionEntry } from "@earendil-works/pi-coding-agent";
import { checkLocalDatabase, isJsonObject, runBounded, utf8Text } from "./local-mcp.ts";
import { containsArchiveSecret, isSafeMemoryText, isSensitivePath, unsafeText } from "./sensitive-text.ts";

type JsonObject = Record<string, unknown>;
type Cursor = { time: number; id: string };
type SessionMetadata = Cursor & { session: string; role: "user" | "assistant"; title: string | null; note: string | null };
type SessionItem = SessionMetadata & { text: string };
export type SessionRequest = { op: "status" | "occupied" } | { op: "toggle"; enabled: boolean } |
  { op: "put"; items: SessionItem[]; since?: number } |
  { op: "list"; after?: Cursor; session?: string; limit: number } |
  { op: "get" | "delete"; id: string } | { op: "edit"; id: string; title: string | null; note: string | null };
export type SessionTarget = { command: string; cwd: string; db: string; project: string; signal: AbortSignal };
export type SessionAccess = {
  request: (request: SessionRequest) => Promise<JsonObject>;
  recheck: () => Promise<void>;
  signal: AbortSignal;
};

const MAX_WIRE = 8 * 1024 * 1024;
const MAX_ROWS = 20_000;
const MAX_BATCH = 200;
const PAGE = 20;
const MAX_TEXT = 32 * 1024;
const MAX_TITLE = 256;
const MAX_NOTE = 4096;
const FORMAT = { type: "aimem-session", version: 1 };
const ATTACHMENT = /<\/?(?:file|attachment)(?:\s|>|$)/iu;
const UNAVAILABLE = "Session archive unavailable. Use a current AiMem CLI and a marked local Codes database.";
const BAD_RESPONSE = "Invalid local AiMem session response.";
const BAD_IMPORT = "Unsupported or ambiguous session file. Use AiMem session JSONL v1 or a linear Pi session JSONL v3.";
const USAGE = "Usage: /aimem session | /aimem session sync [on|off]\n" +
  "/aimem session import <file>\n/aimem session export <jsonl|md> <project|session ID|items ID[,ID...]> <new-file>";

function safeText(value: string, limit: number): boolean {
  return value.length <= limit && Buffer.byteLength(value) <= limit && !/[\ud800-\udfff]/u.test(value) &&
    !ATTACHMENT.test(value) && !unsafeText.test(value) && !containsArchiveSecret(value);
}

function validId(value: unknown): value is string {
  return typeof value === "string" && /^[A-Za-z0-9_-]{1,128}$/.test(value) && safeText(value, 128);
}

function epoch(time: unknown): time is number {
  return typeof time === "number" && Number.isSafeInteger(time) && time > 0;
}

function stamp(value: unknown): number | undefined {
  if (typeof value !== "string" || !/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z$/.test(value)) return;
  const time = Date.parse(value);
  if (epoch(time) && new Date(time).toISOString() === value) return time;
}

function cursor(value: unknown): value is Cursor {
  return isJsonObject(value) && validId(value.id) && epoch(value.time);
}

function after(left: Cursor, right: Cursor | undefined): boolean {
  return !right || left.time > right.time || (left.time === right.time && left.id > right.id);
}

function metadata(value: unknown): SessionMetadata | undefined {
  if (!isJsonObject(value)) return;
  const { id, session, time, role, title, note } = value;
  if (!validId(id) || !validId(session) || !epoch(time) || (role !== "user" && role !== "assistant") ||
      (title !== null && typeof title !== "string") || (note !== null && typeof note !== "string")) return;
  return { id, session, time, role, title: title && safeText(title, MAX_TITLE) ? title : null,
    note: note && safeText(note, MAX_NOTE) ? note : null };
}

export async function sessionRequest(target: SessionTarget, request: SessionRequest): Promise<JsonObject> {
  const input = JSON.stringify(request) + "\n";
  if (Buffer.byteLength(input) > MAX_WIRE) throw new Error("AiMem session request exceeds the local size limit.");
  const { command, cwd, db, project, signal } = target;
  signal.throwIfAborted();
  await checkLocalDatabase(db, "Session archive");
  const output = utf8Text(await runBounded(command, ["--codes", "--db-path", db, "session", "--project", project], cwd,
    15_000, 1024 * 1024, UNAVAILABLE, { input, signal }));
  signal.throwIfAborted();
  try {
    const result: unknown = JSON.parse(output ?? "");
    if (isJsonObject(result) && !("error" in result)) return result;
  } catch { /* Do not expose subprocess output. */ }
  throw new Error(BAD_RESPONSE);
}

export async function sessionSync(archive: SessionAccess, enabled?: boolean): Promise<{ enabled: boolean; since: number | null }> {
  const state = await archive.request(enabled === undefined ? { op: "status" } : { op: "toggle", enabled });
  if (state.enabled === true && epoch(state.since)) return { enabled: true, since: state.since };
  if (state.enabled === false && state.since === null) return { enabled: false, since: null };
  throw new Error(BAD_RESPONSE);
}

async function listPage(archive: SessionAccess, previous?: Cursor, session?: string) {
  const result = await archive.request({ op: "list", after: previous, session, limit: PAGE });
  if (!Array.isArray(result.items) || result.items.length > PAGE) throw new Error(BAD_RESPONSE);
  let last = previous;
  const items = result.items.map((row) => {
    const parsed = metadata(row);
    if (!parsed || !after(parsed, last) || (session !== undefined && parsed.session !== session)) throw new Error(BAD_RESPONSE);
    last = parsed;
    return parsed;
  });
  const next = result.next;
  if (next === null) return { items, next: null };
  if (!cursor(next) || !last || items.length === 0 || last.id !== next.id || last.time !== next.time) throw new Error(BAD_RESPONSE);
  return { items, next: { time: next.time, id: next.id } };
}

export async function sessionListMetadata(archive: SessionAccess, options: { after?: unknown; session?: unknown }) {
  if ((options.after !== undefined && !cursor(options.after)) || (options.session !== undefined && !validId(options.session))) {
    throw new Error("Invalid archive session ID or page cursor.");
  }
  const start = options.after && { time: options.after.time, id: options.after.id };
  const { items, next } = await listPage(archive, start, options.session);
  // Titles and notes are user text too; only fixed-format metadata is model-visible.
  return { items: items.map(({ id, session, time, role }) => ({ id, session, time, role })), next };
}

async function getItem(archive: SessionAccess, id: string): Promise<SessionItem | undefined> {
  const { item } = await archive.request({ op: "get", id });
  if (item === null) return;
  const parsed = metadata(item);
  if (!parsed || parsed.id !== id || !isJsonObject(item) || typeof item.text !== "string") throw new Error(BAD_RESPONSE);
  if (item.text.trim() && safeText(item.text, MAX_TEXT)) return { ...parsed, text: item.text };
}

async function putBatch(archive: SessionAccess, items: SessionItem[], since?: number): Promise<number> {
  const { added } = await archive.request({ op: "put", items, since });
  if (typeof added !== "number" || !Number.isInteger(added) || added < 0 || added > items.length) throw new Error(BAD_RESPONSE);
  return added;
}

function* batches(items: SessionItem[]) {
  let batch: SessionItem[] = [];
  let bytes = 128;
  for (const item of items) {
    const length = Buffer.byteLength(JSON.stringify(item)) + 1;
    if (batch.length === MAX_BATCH || bytes + length > MAX_WIRE) {
      yield batch;
      batch = [];
      bytes = 128;
    }
    batch.push(item);
    bytes += length;
  }
  if (batch.length) yield batch;
}

function conversationText(content: unknown): string | undefined {
  let text: string;
  if (typeof content === "string") text = content;
  else if (Array.isArray(content)) {
    const parts: string[] = [];
    let length = 0;
    for (const block of content) {
      if (!isJsonObject(block) || block.type !== "text") continue;
      if (typeof block.text !== "string") return;
      length += block.text.length;
      if (length > MAX_TEXT) return;
      if (block.text) parts.push(block.text);
    }
    // Pi does not escape CLI @file delimiters inside attachments. Drop the whole message if marked.
    if (!safeText(parts.join(""), MAX_TEXT)) return;
    text = parts.join("\n");
  } else return;
  if (safeText(text, MAX_TEXT) && text.trim()) return text.trim();
}

function projectConversation(session: string, branch: readonly unknown[], newIds?: Set<string>, since = 0): SessionItem[] {
  if (!validId(session)) return [];
  const edits = new Map<string, unknown>();
  for (const entry of branch) {
    if (isJsonObject(entry) && entry.type === "context_edit" && typeof entry.targetId === "string") {
      edits.set(entry.targetId, isJsonObject(entry.replacement) ? entry.replacement.content : null);
    }
  }
  return branch.flatMap((entry) => {
    if (!isJsonObject(entry) || entry.type !== "message" || !validId(entry.id) ||
        (newIds && !newIds.has(entry.id)) || !isJsonObject(entry.message)) return [];
    const time = stamp(entry.timestamp);
    const { role, content } = entry.message;
    if (!time || time <= since || (role !== "user" && role !== "assistant")) return [];
    const text = conversationText(edits.has(entry.id) ? edits.get(entry.id) : content);
    if (!text) return [];
    const id = createHash("sha256").update(`${session}\0${entry.id}`).digest("hex");
    return [{ id, session, time, role, text, title: null, note: null }];
  });
}

export async function archiveSettled(archive: SessionAccess, session: string, branch: SessionEntry[], newIds: Set<string>) {
  const { since } = await sessionSync(archive);
  if (since === null) return;
  const items = projectConversation(session, branch, newIds, since);
  for (const batch of batches(items)) await putBatch(archive, batch, since);
}

const PI_TYPES = new Set(["message", "context_edit", "compaction", "branch_summary", "custom", "custom_message", "usage",
  "label", "session_info", "model_change", "thinking_level_change"]);

function importRecord(line: string): unknown {
  const parsed: unknown = JSON.parse(line);
  const objects: (Set<string> | null)[] = [];
  for (let i = 0; i < line.length; i++) {
    const token = line[i];
    if (token === "{" || token === "[") {
      if (objects.length === 64) throw new Error(BAD_IMPORT);
      objects.push(token === "{" ? new Set() : null);
    } else if (token === "}" || token === "]") objects.pop();
    else if (token === '"') {
      const start = i++;
      for (; line[i] !== '"'; i++) if (line[i] === "\\") i++;
      let end = i + 1;
      while (line[end] === " " || line[end] === "\t" || line[end] === "\r") end++;
      if (line[end] !== ":") continue;
      // JSON.parse alone silently accepts duplicate keys, making a source or projection ambiguous.
      const key: string = JSON.parse(line.slice(start, i + 1));
      const keys = objects.at(-1);
      if (!keys || keys.has(key)) throw new Error(BAD_IMPORT);
      keys.add(key);
    }
  }
  return parsed;
}

function importRows(source: string): { items: SessionItem[]; sourceType: string; omitted: number } {
  const lines = source.trimEnd().split("\n");
  if (lines.length > MAX_ROWS + 1) throw new Error("Session file exceeds the local entry limit.");
  let records: unknown[];
  try { records = lines.map(importRecord); }
  catch { throw new Error(BAD_IMPORT); }
  const [header, ...rows] = records;
  if (!isJsonObject(header)) throw new Error(BAD_IMPORT);
  if (header.type === FORMAT.type && header.version === FORMAT.version && Object.keys(header).length === 2) {
    const items: SessionItem[] = [];
    const ids = new Set<string>();
    for (const row of rows) {
      const item = metadata(row);
      if (!item || !isJsonObject(row) || Object.keys(row).length !== 7 || ids.has(item.id) || typeof row.text !== "string") {
        throw new Error(BAD_IMPORT);
      }
      ids.add(item.id);
      if (safeText(row.text, MAX_TEXT) && row.text.trim()) items.push({ ...item, text: row.text });
    }
    return { items, sourceType: "AiMem session JSONL v1", omitted: rows.length - items.length };
  }
  if (header.type !== "session" || header.version !== 3 || !validId(header.id) || !stamp(header.timestamp) ||
      typeof header.cwd !== "string") throw new Error(BAD_IMPORT);
  let parent: string | null = null;
  let messages = 0;
  const entries = new Map<string, JsonObject>();
  for (const row of rows) {
    if (!isJsonObject(row) || !validId(row.id) || entries.has(row.id) || row.parentId !== parent || !stamp(row.timestamp) ||
        typeof row.type !== "string" || !PI_TYPES.has(row.type)) throw new Error(BAD_IMPORT);
    if (row.type === "message") {
      if (!isJsonObject(row.message) || typeof row.message.role !== "string") throw new Error(BAD_IMPORT);
      if (row.message.role === "user" || row.message.role === "assistant") {
        if (typeof row.message.content !== "string" && !Array.isArray(row.message.content)) throw new Error(BAD_IMPORT);
        messages++;
      }
    }
    if (row.type === "context_edit") {
      const target = validId(row.targetId) ? entries.get(row.targetId) : undefined;
      if (!(target?.type === "message" || target?.type === "custom_message") ||
          !(row.replacement === null || (isJsonObject(row.replacement) &&
            (typeof row.replacement.content === "string" || Array.isArray(row.replacement.content))))) throw new Error(BAD_IMPORT);
    }
    entries.set(row.id, row);
    parent = row.id;
  }
  const items = projectConversation(header.id, rows);
  return { items, sourceType: "Pi session JSONL v3", omitted: messages - items.length };
}

async function readImport(path: string, signal: AbortSignal): Promise<string> {
  const file = await open(path, constants.O_RDONLY | constants.O_NONBLOCK | constants.O_NOFOLLOW).catch(() => undefined);
  if (!file) throw new Error("Cannot open the selected local session file.");
  try {
    const info = await file.stat();
    const canonical = await realpath(path);
    if (!info.isFile() || info.size > MAX_WIRE || isSensitivePath(canonical, true)) throw new Error();
    const buffer = Buffer.alloc(MAX_WIRE + 1);
    let offset = 0;
    while (offset < buffer.length) {
      signal.throwIfAborted();
      const { bytesRead } = await file.read(buffer, offset, buffer.length - offset, offset);
      if (!bytesRead) break;
      offset += bytesRead;
    }
    const text = offset <= MAX_WIRE && utf8Text(buffer.subarray(0, offset));
    if (text) return text;
  } catch { signal.throwIfAborted(); }
  finally { await file.close(); }
  throw new Error("Choose a non-empty, non-sensitive UTF-8 session file of at most 8 MiB.");
}

function localPath(cwd: string, value: string): string {
  if (!value || !isSafeMemoryText(value) || Buffer.byteLength(value) > 4096 || /\p{Cc}/u.test(value) || isSensitivePath(value, true)) {
    throw new Error("Choose a local session file path without sensitive names or control characters.");
  }
  return resolve(cwd, value);
}

function label(item: SessionMetadata): string {
  const date = new Date(item.time);
  const time = Number.isFinite(date.getTime()) ? date.toISOString() : `${item.time} ms`;
  return `${time} · ${item.role} · ${item.session} / ${item.id}${item.title ? ` · ${item.title.replace(/\s+/gu, " ")}` : ""}`;
}

async function importCommand(ctx: ExtensionCommandContext, archive: SessionAccess, path: string): Promise<string> {
  const { signal } = archive;
  const { items, sourceType, omitted } = importRows(await readImport(path, signal));
  if (!items.length) return "No eligible session items to import.";
  await archive.recheck();
  const samples = items.slice(0, 3).map((item) => `${label(item)}\n${item.text.slice(0, 300)}${item.text.length > 300 ? "…" : ""}`);
  signal.throwIfAborted();
  const confirmed = await ctx.ui.confirm("Import selected file into this project's local session archive?",
    `${sourceType}: ${items.length} eligible item(s), ${omitted} omitted. Preview only; no model context is changed.\n\n${samples.join("\n\n")}`, { signal });
  if (!confirmed) return "Session import cancelled.";
  let added = 0;
  for (const batch of batches(items)) {
    try { added += await putBatch(archive, batch); }
    catch {
      signal.throwIfAborted();
      throw new Error(`Session import stopped. ${added} addition(s) were confirmed; retrying the same file does not overwrite existing items.`);
    }
  }
  return `Imported ${added} of ${items.length} eligible session item(s); existing or deleted items were not restored.`;
}

async function publishNewFile(path: string, output: string, recheck: () => Promise<void>, signal: AbortSignal) {
  const dir = await realpath(dirname(path)).catch(() => undefined);
  if (!dir || isSensitivePath(dir, true)) throw new Error("Choose an existing, non-sensitive export directory.");
  const temporary = join(dir, `.aimem-session-${randomUUID()}.tmp`);
  const file = await open(temporary, "wx", 0o600).catch(() => undefined);
  if (!file) throw new Error("Cannot create a local session export in that directory.");
  try {
    try {
      await file.writeFile(output, { signal });
      await file.sync();
    } finally { await file.close(); }
    await recheck();
    signal.throwIfAborted();
    // Link publishes a complete file and atomically refuses existing files, including symlinks.
    await link(temporary, join(dir, basename(path)));
  } catch (error) {
    signal.throwIfAborted();
    throw new Error((error as NodeJS.ErrnoException).code === "EEXIST" ? "Session export destination already exists." : "Session export was not written.");
  } finally { await rm(temporary, { force: true }).catch(() => {}); }
}

function markdown(item: SessionItem): string {
  const indent = (value: string) => value.split(/\r\n?|\n/u).map((line) => `    ${line}`).join("\n");
  return `## ${item.role} · ${item.time} · ${item.session} / ${item.id}\n\n` +
    (item.title ? `${indent(`Title: ${item.title}`)}\n\n` : "") +
    (item.note ? `${indent(`Note: ${item.note}`)}\n\n` : "") + `${indent(item.text)}\n\n`;
}

async function exportCommand(ctx: ExtensionCommandContext, archive: SessionAccess, command: string): Promise<string> {
  const args = /^(jsonl|md|markdown) (?:(project)|session ([^ ]+)|items ([^ ]+)) (.+)$/u.exec(command);
  if (!args) return USAGE;
  const [, format, , session, selected, rawPath] = args;
  const ids = selected?.split(",");
  if ((session !== undefined && !validId(session)) || (ids && (ids.length > MAX_BATCH || !ids.every(validId)))) {
    throw new Error("Provide a valid session ID or up to 200 comma-separated item IDs.");
  }
  const path = localPath(ctx.cwd, rawPath);
  const json = format === "jsonl";
  const output = [json ? `${JSON.stringify(FORMAT)}\n` : "# AiMem session archive\n\nLocal snapshots; not Pi replay data.\n\n"];
  let count = 0, skipped = 0, bytes = Buffer.byteLength(output[0]);
  async function add(id: string) {
    const item = await getItem(archive, id);
    if (!item || (session !== undefined && item.session !== session)) { skipped++; return; }
    const line = json ? `${JSON.stringify(item)}\n` : markdown(item);
    bytes += Buffer.byteLength(line);
    if (++count > MAX_ROWS || bytes > MAX_WIRE) throw new Error("Session export exceeds the local file limit. Select a smaller export.");
    output.push(line);
  }
  if (ids) {
    for (const id of new Set(ids)) await add(id);
  } else {
    let next: Cursor | null = null;
    do {
      const page = await listPage(archive, next ?? undefined, session);
      for (const item of page.items) await add(item.id);
      next = page.next;
      if (count + skipped > MAX_ROWS) throw new Error("Session export exceeds the local entry limit. Select a smaller export.");
    } while (next);
  }
  if (!count) return "No eligible session items to export.";
  await publishNewFile(path, output.join(""), archive.recheck, archive.signal);
  return `Exported ${count} session item(s)${skipped ? `; skipped ${skipped} unavailable item(s)` : ""}.`;
}

async function browse(ctx: ExtensionCommandContext, archive: SessionAccess): Promise<string> {
  const { signal } = archive;
  let previous: Cursor | undefined;
  for (;;) {
    const { items, next } = await listPage(archive, previous);
    if (!items.length) return "No session items on this page.";
    await archive.recheck();
    const labels = items.map(label);
    const choice = await ctx.ui.select("AiMem project session archive (local only)", [...labels, ...(next ? ["Next page"] : []), "Close"], { signal });
    signal.throwIfAborted();
    if (choice === "Next page" && next) { previous = next; continue; }
    const selected = choice === undefined ? undefined : items[labels.indexOf(choice)];
    if (!selected) return "Session archive closed.";
    const action = await ctx.ui.select("Selected archive item", ["Preview", "Edit title and note", "Delete", "Back"], { signal });
    signal.throwIfAborted();
    if (action === "Preview") {
      const item = await getItem(archive, selected.id);
      await archive.recheck();
      if (item) await ctx.ui.editor("Local preview only (changes are discarded)", `${label(item)}\n\n${item.note ? `Note: ${item.note}\n\n` : ""}${item.text}`);
      else ctx.ui.notify("Session item unavailable or withheld by the local filter.", "warning");
    } else if (action === "Edit title and note") {
      await archive.recheck();
      const title = await ctx.ui.editor("Archive title (empty clears it)", selected.title ?? "");
      signal.throwIfAborted();
      if (title === undefined) continue;
      const note = await ctx.ui.editor("Archive note (empty clears it)", selected.note ?? "");
      signal.throwIfAborted();
      if (note === undefined) continue;
      if (!safeText(title, MAX_TITLE) || !safeText(note, MAX_NOTE)) throw new Error("Title or note is too long or contains unsafe text.");
      const { changed } = await archive.request({ op: "edit", id: selected.id, title: title.trim() || null, note: note.trim() || null });
      if (typeof changed !== "boolean") throw new Error(BAD_RESPONSE);
      ctx.ui.notify(changed ? "Session item updated." : "Session item not changed.", "info");
    } else if (action === "Delete") {
      if (!await ctx.ui.confirm("Delete this archived item?", "This does not delete or edit the native Pi session.", { signal })) continue;
      const { changed } = await archive.request({ op: "delete", id: selected.id });
      if (typeof changed !== "boolean") throw new Error(BAD_RESPONSE);
      ctx.ui.notify(changed ? "Session item deleted." : "Session item not changed.", "info");
    } else if (action === undefined) return "Session archive closed.";
  }
}

export async function sessionCommand(ctx: ExtensionCommandContext, archive: SessionAccess, command: string): Promise<void> {
  const sync = /^sync(?: (on|off))?$/.exec(command);
  let message: string;
  if (sync) {
    const state = await sessionSync(archive, sync[1] === undefined ? undefined : sync[1] === "on");
    message = `Session sync: ${state.enabled ? "on" : "off"} for this project.`;
  } else if (!command || command.startsWith("import ") || command.startsWith("export ")) {
    if (!ctx.hasUI || !ctx.isIdle() || ctx.hasPendingMessages()) throw new Error("Session archive requires an idle Pi UI with no queued messages.");
    message = command.startsWith("import ") ? await importCommand(ctx, archive, localPath(ctx.cwd, command.slice(7))) :
      command.startsWith("export ") ? await exportCommand(ctx, archive, command.slice(7)) : await browse(ctx, archive);
  } else message = USAGE;
  archive.signal.throwIfAborted();
  ctx.ui.notify(message, message === USAGE ? "warning" : "info");
}
