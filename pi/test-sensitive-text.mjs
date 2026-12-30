import assert from "node:assert/strict";
import { containsArchiveSecret, isSafeMemoryText, isSensitivePath, sensitiveTextLimit } from "./sensitive-text.ts";
import { readSession, recallToolEvidence, searchSession, sessionRecallLimits } from "./session-recall.ts";

const fakeToken = "ghp_fixtureOnly1234567890";
const fakeKey = "-----BEGIN OPENSSH PRIVATE KEY-----\nfixture-key-body\n-----END OPENSSH PRIVATE KEY-----";
for (const text of [fakeToken, fakeKey, "-----END PRIVATE KEY-----", "github_pat_fixtureOnly1234567890",
  '"clientSecret": "fixture-literal"', 'export DB_PASSWORD=fixture-password', 'pwd: fixture',
  'curl --api-key fixture-flag', 'Authorization: Bearer fixture-auth', 'Authorization: Basic Zml4dHVyZQ==',
  'https://fixture:fake-value@example.test', 'API_TOKEN:\n  fixture-multiline', 'token=fixture\x1b[31m-value']) {
  assert.equal(isSafeMemoryText(text), false, text);
}
const ordinaryCode = [
  'const token = await nextToken();', 'const opts = { token: process.env.API_TOKEN };',
  'type Auth = { token: string };', 'const tokenCount = parts.length;',
  'import { token } from "./token.ts";', 'if (token === previous) return true;',
  'console.log("Completed with 0 failures");', 'npm run task-create-worker',
].join("\n");
assert.equal(isSafeMemoryText(ordinaryCode), true);
assert.equal(containsArchiveSecret('TOKEN_SUFFIX=fixture-legacy-match'), true);
assert.equal(isSensitivePath("src/token.ts"), false);
assert.equal(isSensitivePath("src/token.ts", true), true);
assert.equal(isSensitivePath("/tmp/fixture/.ssh/config"), true);
assert.equal(isSensitivePath("./.env.local"), true);

const block = text => ({ type: "text", text });
const message = (id, role, content, extra) => ({ id, type: "message", message: { role, content, ...extra } });
const keep = message("keep", "user", "Current note");
const compaction = { id: "compaction", type: "compaction", firstKeptEntryId: keep.id };
const session = (...history) => ({ getSessionId: () => "fixture", getBranch: () => [...history, keep, compaction], buildContextEntries: () => [keep] });
const ref = id => `pi-session:fixture:${id}`;
const offset = sessionRecallLimits.page;
const crossPage = `${"a ".repeat(offset / 2 - 2)}${fakeToken}`;
assert.ok(crossPage.indexOf(fakeToken) < offset && crossPage.length > offset);
const splitToken = [block("Neighboring text"), block(fakeToken.slice(0, 7)), block(fakeToken.slice(7))];
const history = session(
  message("boundary", "user", `Find this note. ${crossPage}`),
  message("split", "assistant", splitToken),
  message("clean", "assistant", ordinaryCode),
  message("private", "user", `Locate this old key: ${fakeKey}`),
  message("huge", "user", `Unscanned note ${"x".repeat(sensitiveTextLimit)}`),
  message("long", "user", `${"界".repeat(offset)}Next clean page`),
);
for (const query of ["Find this note", "Neighboring text", fakeToken.slice(0, 7), fakeToken.slice(7), "Locate this old key", "Unscanned note"]) {
  assert.equal(searchSession(history, query), searchSession(history, "no fixture matches"));
}
for (const id of ["boundary", "split", "private", "huge"]) {
  for (const pageOffset of [0, offset, offset - 1, offset + 1]) {
    assert.equal(readSession(history, ref(id), pageOffset), "[Text omitted: possible sensitive data or unsafe input]");
  }
}
assert.match(searchSession(history, "Completed with 0 failures"), /pi-session:fixture:clean/);
const clean = readSession(history, ref("clean"), 0, true);
assert.ok(clean.includes(ordinaryCode));
assert.doesNotMatch(clean, /fixtureOnly|fixture-key-body|Neighboring text|Locate this old key/);
assert.match(readSession(history, ref("long")), /Continue with offset 2400/);
assert.match(readSession(history, ref("long"), offset), /Next clean page/);

function evidence(toolName, args, content) {
  const toolCallId = "fixture-call";
  const branch = session(
    message("request", "assistant", [{ type: "toolCall", id: toolCallId, name: toolName, arguments: args }]),
    message("result", "toolResult", content, { toolCallId, toolName, isError: false }),
  );
  assert.match(recallToolEvidence(branch, toolName), /Historical tool status/);
  return JSON.parse(recallToolEvidence(branch, toolName, { includeText: true }).split("\n").slice(1).join("\n"));
}
const safeCommand = "node --test src/token.test.js";
for (const blocks of [[block(crossPage)], splitToken, [block("DB_PASSWORD="), block("fixture-unquoted")],
  [block(fakeKey.slice(0, 21)), block(fakeKey.slice(21))], [block(`Unsafe output ${"x".repeat(sensitiveTextLimit)}`)]]) {
  const result = evidence("bash", { command: safeCommand }, blocks);
  assert.equal(result.command, safeCommand);
  assert.match(result.output, /^\[Text omitted:/);
  assert.equal(result.outputTruncated, undefined);
}
for (const command of ["cat .env.local", `echo ${"x".repeat(590)} ${fakeToken}`]) {
  const result = evidence("bash", { command }, [block("naked-private-value")]);
  assert.match(result.command, /^\[Text omitted:/);
  assert.match(result.output, /^\[Text omitted:/);
}
assert.match(evidence("read", { path: "./fixture.key" }, [block("naked-private-value")]).output, /^\[Text omitted:/);
const safeArgs = { command: safeCommand };
const safeOutput = [block(ordinaryCode), block("Next line")];
const result = evidence("bash", safeArgs, safeOutput);
assert.equal(result.command, safeCommand);
assert.equal(result.output, `${ordinaryCode}\nNext line`);
assert.equal(safeArgs.command, safeCommand);
assert.equal(safeOutput[0].text, ordinaryCode);
const truncated = evidence("bash", { command: safeCommand }, [block("x".repeat(offset + 2))]);
assert.equal(truncated.output, "x".repeat(offset));
assert.equal(truncated.outputTruncated, true);
console.log("sensitive-text: passed (known markers, ordinary code, history search and paging, split and bounded tool evidence)");
