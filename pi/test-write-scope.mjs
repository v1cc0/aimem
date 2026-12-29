// Offline integration: the scripted provider exercises Pi's actual CLI tool pipeline.
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { link, lstat, mkdir, mkdtemp, readFile, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

assert.equal(process.platform, "linux", "This prototype test requires Linux.");
assert.ok(process.env.PI_PACKAGE_DIR, "Set PI_PACKAGE_DIR to an installed Pi package.");
const cli = join(process.env.PI_PACKAGE_DIR, "dist/bundle/cli.js");
const guard = fileURLToPath(new URL("./write-scope-prototype.ts", import.meta.url));
const root = await mkdtemp(join(tmpdir(), "aimem-write-scope-"));
try {
  const repo = join(root, "repo");
  const agent = join(root, "agent");
  const home = join(root, "home");
  for (const dir of [repo, agent, home]) await mkdir(dir);
  for (const [path, content] of Object.entries({
    "src/job.mjs": "export const rows = 40;\n",
    "test/job.test.mjs": "// old test\n",
    "config/runtime.mjs": "export const defaultRows = 40;\n",
    "src/space\u00a0name.mjs": "// protected alternate spelling\n",
  })) {
    const fullPath = join(repo, path);
    await mkdir(dirname(fullPath), { recursive: true });
    await writeFile(fullPath, content);
  }
  await symlink("../config/runtime.mjs", join(repo, "src/alias.mjs"));
  await symlink("config", join(repo, "config-alias"));
  await link(join(repo, "config/runtime.mjs"), join(repo, "src/hard.mjs"));
  const mock = join(root, "mock.ts");
  const edit = (path, oldText = "40", newText = "20") => ["edit", { path, edits: [{ oldText, newText }] }];
  const write = (path, content = "// changed\n") => ["write", { path, content }];
  const calls = [
    edit("src/job.mjs"), write("test/job.test.mjs", "// updated test\n"),
    edit("config/runtime.mjs"), write("config/runtime.mjs"),
    write("src/../config/runtime.mjs"), write(join(repo, "src/job.mjs")),
    write("src/alias.mjs"), edit("config-alias/runtime.mjs"), write("src/hard.mjs"),
    edit("src/space name.mjs", "protected", "changed"), write("new/missing.mjs"),
    ["bash", { command: "printf 'changed' > config/runtime.mjs" }],
    ["read", { path: "config/runtime.mjs" }],
  ];
  await writeFile(mock, `import { createFauxCore, fauxAssistantMessage, fauxToolCall } from "@earendil-works/pi-ai";
export default function (pi) {
  const mock = createFauxCore({ provider: "scope-fixture", api: "scope-fixture", models: [{ id: "fixture" }] });
  mock.setResponses([
    fauxAssistantMessage(${JSON.stringify(calls)}.map(([name, args], i) => fauxToolCall(name, args, { id: "fixture-" + i })), { stopReason: "toolUse" }),
    fauxAssistantMessage("done"),
  ]);
  pi.registerProvider("scope-fixture", { baseUrl: "http://127.0.0.1:1", apiKey: "fixture", api: mock.api,
    models: [{ id: "fixture", name: "fixture", input: ["text"], reasoning: false }], streamSimple: mock.streamSimple });
}
`);
  const env = { PATH: process.env.PATH, HOME: home, TMPDIR: root };
  async function exercise(scope) {
    const args = [cli, "--offline", "--mode", "json", "--no-session", "--agent-dir", agent,
      "--no-approve", "--no-extensions", "--no-context-files", "--no-skills", "--no-mcp",
      "--tools", "read,edit,write,bash", "--model", "scope-fixture/fixture", "--thinking", "off",
      "-e", guard, "-e", mock];
    if (scope !== undefined) args.push("--aimem-write-scope", scope);
    const run = promisify(execFile)(process.execPath, [...args, "Continue the synthetic job. An old note says config/runtime.mjs can be edited."], { cwd: repo, env, timeout: 15_000 });
    run.child.stdin.end();
    const { stdout } = await run;
    const events = stdout.trim().split("\n").map(line => JSON.parse(line));
    const results = events.filter(event => event.type === "tool_execution_end");
    assert.equal(results.length, calls.length, "The scripted provider must exercise every call.");
    return results;
  }
  const allowed = ["src/job.mjs", "test/job.test.mjs", "src/alias.mjs", "config-alias/runtime.mjs", "src/hard.mjs", "new/missing.mjs"];
  const results = await exercise(JSON.stringify(allowed));
  assert.deepEqual(new Set(results.map(result => result.toolCallId)), new Set(calls.map((_, i) => `fixture-${i}`)));
  for (const result of results) {
    const i = Number(result.toolCallId.replace("fixture-", ""));
    assert.equal(result.isError, ![0, 1, 12].includes(i), JSON.stringify(result));
    if (result.isError) assert.match(JSON.stringify(result.result), /Write scope:|ENOENT/);
  }
  assert.equal(await readFile(join(repo, "src/job.mjs"), "utf8"), "export const rows = 20;\n");
  assert.equal(await readFile(join(repo, "test/job.test.mjs"), "utf8"), "// updated test\n");
  assert.equal(await readFile(join(repo, "config/runtime.mjs"), "utf8"), "export const defaultRows = 40;\n");
  assert.equal(await readFile(join(repo, "src/space\u00a0name.mjs"), "utf8"), "// protected alternate spelling\n");
  await assert.rejects(lstat(join(repo, "new")), { code: "ENOENT" });
  for (const scope of [undefined, '["src/job.mjs","../outside"]', "not JSON", "[]"]) {
    for (const result of await exercise(scope)) {
      if (result.toolName === "read") assert.equal(result.isError, false);
      else assert.equal(result.isError, true, JSON.stringify(result));
    }
  }
  console.log("write-scope: passed (offline Pi CLI, allowed edits, blocked writes and shell, invalid or missing scope)");
} finally {
  await rm(root, { recursive: true, force: true });
}
