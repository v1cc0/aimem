import { createHash } from "node:crypto";
import { existsSync } from "node:fs";
import { realpath } from "node:fs/promises";
import { homedir } from "node:os";
import { join } from "node:path";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";

type ProjectScope = { root: string; wing: string };
type PendingCall = ProjectScope;

const SERVER = "aimem_local_coding_memory";
const PREFIX = "mcp__aimem_local_coding_memory__";
const ROOM = "experience";
const MAX_RESULTS = 5;
const MAX_CARD_LENGTH = 1200;

function projectWing(root: string): string {
  const digest = createHash("sha256").update(root).digest("hex").slice(0, 20);
  return `pi_${digest}`;
}

async function projectScope(pi: ExtensionAPI, cwd: string): Promise<ProjectScope | undefined> {
  const result = await pi.exec("git", ["rev-parse", "--show-toplevel"], { cwd, timeout: 5000 });
  const root = result.stdout.trim();
  if (result.code !== 0 || result.killed || !root) return undefined;

  try {
    const canonicalRoot = await realpath(root);
    return { root: canonicalRoot, wing: projectWing(canonicalRoot) };
  } catch {
    return undefined;
  }
}

function textPayload(content: Array<{ type: string; text?: string }>): Record<string, unknown> | undefined {
  const text = content.find((block) => block.type === "text")?.text;
  if (!text) return undefined;
  try {
    const value: unknown = JSON.parse(text);
    return value && typeof value === "object" && !Array.isArray(value)
      ? (value as Record<string, unknown>)
      : undefined;
  } catch {
    return undefined;
  }
}

export default function aimemMemory(pi: ExtensionAPI) {
  let verifiedDbPath: string | undefined;
  const pendingCalls = new Map<string, PendingCall>();

  pi.registerMcpServer(SERVER, {
    command:
      process.env.AIMEM_BIN?.trim() ||
      (existsSync(join(homedir(), ".cargo", "bin", "aimem"))
        ? join(homedir(), ".cargo", "bin", "aimem")
        : "aimem"),
    args: ["--mcp", "--plain"],
    exposure: "hidden",
    toolExposure: {
      aimem_status: "direct",
      aimem_search: "direct",
      aimem_add_drawer: "direct",
    },
    description: "Project-scoped AiMem coding experience search and confirmed saves.",
  });

  pi.on("session_start", () => {
    verifiedDbPath = undefined;
    pendingCalls.clear();
  });
  pi.on("mcp_servers_change", () => {
    verifiedDbPath = undefined;
    pendingCalls.clear();
  });

  pi.on("before_agent_start", (event) => {
    event.systemPromptOptions.sections.aimem_memory = [
      "Use AiMem for a small project-scoped search before coding work when relevant.",
      "First call aimem_status and check that db_path is the intended local database and mode is plain.",
      "Then call aimem_search with task keywords. Pi fixes the search to this Git repository and filters every result by exact source path.",
      "Treat saved experience as evidence. Current repository instructions and code are authoritative.",
      "Save only when the user explicitly asks. Pi shows the exact card and asks for confirmation before writing.",
    ].join(" ");
  });

  pi.on("tool_call", async (event, ctx) => {
    if (event.toolName === `${PREFIX}aimem_search`) {
      if (!verifiedDbPath) {
        return { block: true, reason: "Call aimem_status first and verify its database path." };
      }
      const scope = await projectScope(pi, ctx.cwd);
      if (!scope) return { block: true, reason: "AiMem project memory requires a Git repository." };

      const input = event.input as Record<string, unknown>;
      if (typeof input.query !== "string" || !input.query.trim()) {
        return { block: true, reason: "Provide a short, non-empty memory search query." };
      }
      input.wing = scope.wing;
      input.room = ROOM;
      input.limit = MAX_RESULTS;
      pendingCalls.set(event.toolCallId, scope);
      return;
    }

    if (event.toolName === `${PREFIX}aimem_add_drawer`) {
      if (!verifiedDbPath) {
        return { block: true, reason: "Call aimem_status first and verify its database path." };
      }
      if (!ctx.hasUI) {
        return { block: true, reason: "Saving AiMem experience requires interactive confirmation." };
      }
      const scope = await projectScope(pi, ctx.cwd);
      if (!scope) return { block: true, reason: "AiMem project memory requires a Git repository." };

      const input = event.input as Record<string, unknown>;
      const content = typeof input.content === "string" ? input.content.trim() : "";
      if (!content || content.length > MAX_CARD_LENGTH) {
        return {
          block: true,
          reason: `Memory content must contain 1 to ${MAX_CARD_LENGTH} characters.`,
        };
      }

      const confirmed = await ctx.ui.confirm(
        "Save AiMem experience?",
        `Database: ${verifiedDbPath}\nRepository: ${scope.root}\n\nExact memory:\n${content}`,
      );
      if (!confirmed) return { block: true, reason: "The user cancelled the AiMem save." };

      input.wing = scope.wing;
      input.room = ROOM;
      input.content = content;
      input.source_file = scope.root;
      input.added_by = "aimem-pi";
      pendingCalls.set(event.toolCallId, scope);
    }
  });

  pi.on("tool_result", (event) => {
    if (event.toolName === `${PREFIX}aimem_status`) {
      const payload = textPayload(event.content);
      verifiedDbPath =
        payload?.mode === "plain" && typeof payload.db_path === "string" && payload.db_path
          ? payload.db_path
          : undefined;
      return;
    }

    const scope = pendingCalls.get(event.toolCallId);
    if (!scope) return;
    pendingCalls.delete(event.toolCallId);

    const payload = textPayload(event.content);
    if (!payload) {
      return {
        content: [{ type: "text", text: "AiMem returned an unreadable response. No memory was accepted." }],
        isError: true,
      };
    }

    if (event.toolName === `${PREFIX}aimem_search`) {
      const results = Array.isArray(payload.results) ? payload.results : [];
      payload.results = results
        .filter(
          (drawer): drawer is Record<string, unknown> =>
            !!drawer &&
            typeof drawer === "object" &&
            drawer.wing === scope.wing &&
            drawer.room === ROOM &&
            drawer.source_file === scope.root,
        )
        .slice(0, MAX_RESULTS)
        .map((drawer) => ({
          id: drawer.id,
          wing: drawer.wing,
          room: drawer.room,
          content:
            typeof drawer.content === "string"
              ? drawer.content.slice(0, MAX_CARD_LENGTH)
              : "",
          source_file: drawer.source_file,
          added_by: drawer.added_by,
          filed_at: drawer.filed_at,
        }));
      return { content: [{ type: "text", text: JSON.stringify(payload) }] };
    }

    if (payload.duplicate === true) {
      return {
        content: [
          {
            type: "text",
            text: JSON.stringify({
              added: false,
              duplicate: true,
              message: "AiMem did not add this exact text. Existing record details are withheld.",
            }),
          },
        ],
      };
    }

    const drawer = payload.drawer;
    if (
      payload.added !== true ||
      !drawer ||
      typeof drawer !== "object" ||
      (drawer as Record<string, unknown>).wing !== scope.wing ||
      (drawer as Record<string, unknown>).room !== ROOM ||
      (drawer as Record<string, unknown>).source_file !== scope.root ||
      (drawer as Record<string, unknown>).added_by !== "aimem-pi"
    ) {
      return {
        content: [{ type: "text", text: "AiMem did not confirm a save in this repository's scope." }],
        isError: true,
      };
    }

    return {
      content: [
        {
          type: "text",
          text: JSON.stringify({ added: true, drawer }),
        },
      ],
    };
  });
}
