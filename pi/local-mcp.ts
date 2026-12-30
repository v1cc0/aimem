import { isUtf8 } from "node:buffer";
import { execFile } from "node:child_process";
import { realpath, stat } from "node:fs/promises";
import { isAbsolute } from "node:path";

type JsonObject = Record<string, unknown>;
export type LocalMcpTarget = { command: string; cwd: string; db: string; operation: string; codes?: boolean; signal?: AbortSignal };
type ToolCall = { name: string; arguments: JsonObject };

const MAX_MCP_INPUT = 256 * 1024;
const MAX_MCP_OUTPUT = 2 * 1024 * 1024;
const MCP_TIMEOUT = 15000;

export function isJsonObject(value: unknown): value is JsonObject {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

export function isAbsolutePath(value: unknown): value is string {
  return typeof value === "string" && isAbsolute(value) && !value.includes("\0");
}

export function runBounded(command: string, args: string[], cwd: string, timeout: number, maxBuffer: number, failure: string,
                           options: { input?: string; env?: NodeJS.ProcessEnv; omitLarge?: boolean; signal?: AbortSignal } = {}): Promise<Buffer | undefined> {
  options.signal?.throwIfAborted();
  return new Promise((resolve, reject) => {
    try {
      const child = execFile(command, args, { cwd, timeout, maxBuffer, env: options.env, signal: options.signal,
        encoding: "buffer", killSignal: "SIGKILL" },
        (error, stdout) => {
          if (options.signal?.aborted) reject(options.signal.reason);
          else if (!error) resolve(stdout);
          else if (options.omitLarge && error.code === "ERR_CHILD_PROCESS_STDIO_MAXBUFFER" &&
                   error.message.startsWith("stdout ")) resolve(undefined);
          else reject(new Error(failure));
        });
      child.stdin?.on("error", () => {});
      child.stdin?.end(options.input);
    } catch {
      reject(new Error(failure));
    }
  });
}

export function utf8Text(data: Buffer | undefined): string | undefined {
  return data && isUtf8(data) ? data.toString("utf8") : undefined;
}

export async function checkLocalDatabase(db: string, operation: string) {
  if (!isAbsolutePath(db) || await realpath(db).catch(() => undefined) !== db ||
      !(await stat(db).catch(() => undefined))?.isFile()) {
    throw new Error(`${operation} requires the pinned, existing AiMem database file.`);
  }
}

function toolPayload(result: JsonObject, operation: string): JsonObject {
  const blocks = result.content;
  if (Array.isArray(blocks) && blocks.length === 1 && isJsonObject(blocks[0]) &&
      blocks[0].type === "text" && typeof blocks[0].text === "string") {
    try {
      const value: unknown = JSON.parse(blocks[0].text);
      if (isJsonObject(value)) return value;
    } catch { /* Never expose tool output in errors. */ }
  }
  throw new Error(`${operation} received an invalid local AiMem tool response.`);
}

export async function callLocalTools(
  { command, cwd, db, operation, codes, signal }: LocalMcpTarget,
  calls: ToolCall[],
  verifyClient?: string,
): Promise<JsonObject[]> {
  const toolCall = (params: ToolCall) => ({ method: "tools/call", params });
  const requests = [
    ...(verifyClient ? [
      { method: "initialize", params: { protocolVersion: "2024-11-05", capabilities: {}, clientInfo: { name: verifyClient, version: "1" } } },
      toolCall({ name: "aimem_status", arguments: {} }),
    ] : []),
    ...calls.map(toolCall),
  ];
  const input = requests.map((request, id) => JSON.stringify({ jsonrpc: "2.0", id, ...request })).join("\n") + "\n";
  if (Buffer.byteLength(input) > MAX_MCP_INPUT) throw new Error(`${operation} exceeded the local AiMem input limit.`);
  signal?.throwIfAborted();
  await checkLocalDatabase(db, operation);
  const failure = `${operation} could not verify the local AiMem 0.6.0 MCP response.`;
  const output = utf8Text(await runBounded(command, ["--mcp", "--plain", ...(codes ? ["--codes"] : []), "--db-path", db], cwd,
    MCP_TIMEOUT, MAX_MCP_OUTPUT, failure, { input, signal }));
  let results: JsonObject[];
  try {
    const lines = output?.trimEnd().split("\n");
    if (lines?.length !== requests.length) throw new Error();
    results = lines.map((line, id) => {
      const response: unknown = JSON.parse(line);
      if (!isJsonObject(response) || response.jsonrpc !== "2.0" || response.id !== id || "error" in response ||
          !isJsonObject(response.result) || response.result.isError) throw new Error();
      return response.result;
    });
  } catch {
    throw new Error(failure);
  }
  if (verifyClient) {
    const [hello, status] = results.splice(0, 2);
    const database = toolPayload(status, operation);
    if (!isJsonObject(hello.serverInfo) || hello.serverInfo.name !== "aimem" ||
        database.mode !== "plain" || database.db_path !== db || (codes && database.db_kind !== "aimem-codes")) {
      throw new Error(`${operation} requires local AiMem in Plain mode on the pinned database${codes ? " with a Codes marker" : ""}.`);
    }
  }
  return results.map((result) => toolPayload(result, operation));
}
