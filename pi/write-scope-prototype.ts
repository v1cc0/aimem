// Opt-in Linux prototype for Pi's local edit/write tools. Never derive scope from session text.
import { constants } from "node:fs";
import { access, lstat, open, readFile, realpath } from "node:fs/promises";
import { relative } from "node:path";
import { createEditToolDefinition, createWriteToolDefinition, type ExtensionAPI } from "@earendil-works/pi-coding-agent";

const flag = "aimem-write-scope";
const readOnlyTools = new Set(["read", "grep", "find", "ls", "aimem_context_search", "aimem_context_read"]);

function validPath(path: unknown): path is string {
  return typeof path === "string" && path.split("/").every(part =>
    part && !/[^a-zA-Z0-9_.-]/.test(part) && ![".", "..", ".git"].includes(part.toLowerCase()));
}

export default function writeScope(pi: ExtensionAPI) {
  pi.registerFlag(flag, { type: "string", description: "JSON array of existing, writable workspace-relative files for this run" });
  const cwd = process.cwd();

  function allowed(path: unknown) {
    const value = pi.getFlag(flag);
    if (process.platform !== "linux" || typeof value !== "string" || !validPath(path)) return false;
    try {
      const paths: unknown = JSON.parse(value);
      return Array.isArray(paths) && paths.every(validPath) && paths.includes(path);
    } catch {
      return false;
    }
  }

  pi.on("tool_call", event => {
    if (readOnlyTools.has(event.toolName)) return;
    if (event.toolName !== "edit" && event.toolName !== "write") {
      return { block: true, reason: "Write scope: this prototype only permits local file edits and read-only tools." };
    }
    if (!allowed(event.input.path)) return { block: true, reason: "Write scope: file is not on the current run's allowlist." };
  });

  // Check the actual path chosen by Pi, including any edit spelling fallback.
  async function checkedPath(absolute: string) {
    const root = await realpath(cwd);
    if (!allowed(relative(cwd, absolute))) throw new Error("Write scope: resolved file is not on the allowlist.");
    const physical = await realpath(absolute);
    if (relative(root, physical) !== relative(cwd, absolute)) throw new Error("Write scope: symbolic links are not allowed.");
    const info = await lstat(absolute, { bigint: true });
    if (!info.isFile() || info.nlink !== 1n) throw new Error("Write scope: only existing regular files with one link are allowed.");
    return { physical, info };
  }

  async function guardedWrite(path: string, content: string) {
    const { physical, info } = await checkedPath(path);
    const handle = await open(physical, constants.O_WRONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
    try {
      const target = await handle.stat({ bigint: true });
      if (!target.isFile() || target.nlink !== 1n || target.dev !== info.dev || target.ino !== info.ino) {
        throw new Error("Write scope: file changed before writing.");
      }
      await handle.truncate();
      await handle.writeFile(content, "utf8");
    } finally {
      await handle.close();
    }
  }

  pi.registerTool(createEditToolDefinition(cwd, { operations: {
    access: async path => access((await checkedPath(path)).physical, constants.R_OK | constants.W_OK),
    readFile: async path => readFile((await checkedPath(path)).physical),
    writeFile: guardedWrite,
  } }));
  pi.registerTool(createWriteToolDefinition(cwd, { operations: {
    // Existing files only: do not create directories before checking the target.
    mkdir: async () => {},
    writeFile: guardedWrite,
  } }));
}
