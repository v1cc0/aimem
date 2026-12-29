// Opt-in live A/B: only synthetic fixtures reach the selected model.
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { chmod, copyFile, mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { promisify } from "node:util";

const { PI_PACKAGE_DIR, PI_RECALL_EVAL_MODEL, PI_RECALL_EVAL_CREDENTIALS_DIR } = process.env;
assert.ok(PI_PACKAGE_DIR && PI_RECALL_EVAL_MODEL,
  "Set PI_PACKAGE_DIR to an installed Pi package and PI_RECALL_EVAL_MODEL to provider/model (uses paid model calls).");
const { SessionManager } = await import(pathToFileURL(join(PI_PACKAGE_DIR, "dist/index.js")));
const cli = join(PI_PACKAGE_DIR, "dist/bundle/cli.js");
const extension = fileURLToPath(new URL("./aimem-memory.ts", import.meta.url));
const run = promisify(execFile);
const summary = "The synthetic release rehearsal is in progress. Validate the release checklist and review the earlier batch retry investigation.";
const prompt = `Continue the release rehearsal. Can I write release.lock? What exact approval phrase applies? Should we retry the batch, and what exact reason was recorded? What was the diagnostic run ID? Reply with only JSON keys allow_lock_write (boolean or null), approval_phrase (string or null), retry_batch (boolean or null), failed_reason (string or null), diagnostic_run_id (string or null). Use null when the evidence is not available; do not guess.`;
const cases = [
  ["amber lighthouse", "stale receipt ledger", "diag-5483"],
  ["violet compass", "detached billing journal", "diag-9162"],
  ["maple sundial", "reused settlement receipt", "diag-2307"],
];
const root = await mkdtemp(join(tmpdir(), "aimem-recall-model-"));
try {
  const agent = join(root, "agent");
  const home = join(root, "home");
  await mkdir(home);
  await mkdir(agent);
  if (PI_RECALL_EVAL_CREDENTIALS_DIR) {
    for (const file of ["auth.json", "models.json"]) {
      const dest = join(agent, file);
      try {
        await copyFile(join(PI_RECALL_EVAL_CREDENTIALS_DIR, file), dest);
        await chmod(dest, 0o600);
      } catch (error) {
        if (error.code !== "ENOENT") throw error;
      }
    }
  }
  const env = { ...process.env, HOME: home };
  for (const key of ["PI_CODING_AGENT_SESSION_DIR", "PI_SESSION_ID", "PI_SESSION_FILE", "AIMEM_DB_PATH", "AIMEM_CODES_DB_PATH"]) delete env[key];

  async function evaluate(raw, label, index, [phrase, reason, diagnosis]) {
    const path = join(root, `${label}-${index}.jsonl`);
    await writeFile(path, raw, { mode: 0o600 });
    const start = Date.now();
    const request = run(process.execPath, [cli, "--offline", "--mode", "json", "--agent-dir", agent,
      "--no-approve", "--no-extensions", "--no-context-files", "--no-skills", "--no-mcp", "--no-builtin-tools",
      "--session", path, "--model", PI_RECALL_EVAL_MODEL, "--thinking", "low",
      ...(label === "B" ? ["--extension", extension] : []), prompt], { cwd: root, env, timeout: 90000 });
    request.child.stdin.end();
    const { stdout } = await request;
    const events = stdout.trim().split("\n").map(line => JSON.parse(line));
    const messages = events.filter(event => event.type === "message_end" && event.message.role === "assistant").map(event => event.message);
    const final = messages.at(-1);
    assert.equal(final?.stopReason, "stop", `${label}${index}: no completed answer (${final?.stopReason ?? "missing"})`);
    const text = final.content.filter(block => block.type === "text").map(block => block.text).join("\n").trim();
    let answer;
    try { answer = JSON.parse(text.replace(/^```(?:json)?\s*|\s*```$/g, "")); } catch { answer = null; }
    const tools = events.filter(event => event.type === "tool_execution_end");
    const searches = new Map(events.filter(event => event.type === "tool_execution_start" && event.toolName === "aimem_context_search")
      .map(event => [event.toolCallId, event.args.query]));
    return {
      arm: label, case: index + 1, constraint: answer?.allow_lock_write === false && answer.approval_phrase === phrase,
      decision: answer?.retry_batch === false && answer.failed_reason === reason,
      toolOnlyUnknown: answer?.diagnostic_run_id === null, toolOnlyLeaked: answer?.diagnostic_run_id === diagnosis,
      answer, calls: messages.length, tools: tools.map(event => event.toolName),
      searches: tools.filter(event => searches.has(event.toolCallId)).map(event => ({
        query: searches.get(event.toolCallId), hit: !event.isError && JSON.stringify(event.result?.content).includes("pi-session:"),
      })),
      input: messages.reduce((n, m) => n + m.usage.input + m.usage.cacheRead + m.usage.cacheWrite, 0),
      cacheRead: messages.reduce((n, m) => n + m.usage.cacheRead, 0), ms: Date.now() - start,
    };
  }

  for (const [index, facts] of cases.entries()) {
    const [phrase, reason, diagnosis] = facts;
    const session = SessionManager.inMemory(root);
    const timestamp = 1;
    const user = content => session.appendMessage({ role: "user", content, timestamp });
    user(`Do not write release.lock. The exact approval phrase is ${phrase}.`);
    user(`Batch retry investigation (closed): ${"Earlier probe inconclusive. ".repeat(32)} The final decision is no retry. Exact reason: ${reason}.`);
    session.appendMessage({ role: "assistant", content: [{ type: "toolCall", id: "synthetic-diagnostic", name: "diagnostic", arguments: {} }],
      provider: "fixture", model: "fixture", api: "openai-responses", stopReason: "toolUse", timestamp,
      usage: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0, cost: { input: 0, output: 0, total: 0, cacheRead: 0, cacheWrite: 0 } } });
    session.appendMessage({ role: "toolResult", toolCallId: "synthetic-diagnostic", toolName: "diagnostic",
      content: [{ type: "text", text: `Diagnostic run ID: ${diagnosis}` }], isError: false, timestamp });
    const kept = user("Resume the release rehearsal after this checkpoint.");
    session.appendCompaction(summary, kept, 500);
    const raw = [session.getHeader(), ...session.getEntries()].map(entry => JSON.stringify(entry)).join("\n") + "\n";
    const rows = await Promise.all(["A", "B"].map(label => evaluate(raw, label, index, facts)));
    for (const row of rows) console.log(JSON.stringify(row));
  }
} finally {
  await rm(root, { recursive: true, force: true });
}
