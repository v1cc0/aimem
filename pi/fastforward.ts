import { realpath } from "node:fs/promises";
import { devNull } from "node:os";
import { callLocalTools, checkLocalDatabase, isAbsolutePath, isJsonObject, runBounded, utf8Text } from "./local-mcp.ts";

export type Capture = { root: string; ref: string; head: string; db: string };

type Scope = { uuid: string; wing: string; source: string };
type JsonObject = Record<string, unknown>;

const ROOM = "commits";
const ACTOR = "aimem-pi-fastforward";
const MAX_BATCH = 10;
const MAX_HISTORY = 4096;
const MAX_MESSAGE = 8 * 1024;
const MAX_PATH_BYTES = 32 * 1024;
const MAX_PATHS = 200;
const MAX_PATCH = 32 * 1024;
const GIT_TIMEOUT = 5000;
const SHA = /^(?:[0-9a-f]{40}|[0-9a-f]{64})$/;
const DIFF_FLAGS = ["--no-ext-diff", "--no-textconv", "--no-renames", "--no-relative", "--ignore-submodules=none"];
const HISTORY_ERROR = "Fastforward cannot verify the cursor on the pinned branch's first-parent history. No commits were captured.";

function object(value: unknown): value is JsonObject {
  return isJsonObject(value);
}

function absolutePath(value: unknown): value is string {
  return isAbsolutePath(value);
}

export function isCapture(value: unknown): value is Capture {
  if (!object(value) || !absolutePath(value.root) || !absolutePath(value.db) ||
      typeof value.head !== "string" || !SHA.test(value.head) || typeof value.ref !== "string") return false;
  const ref = value.ref;
  return ref.startsWith("refs/heads/") && !ref.includes("..") && !ref.includes("@{") && !ref.endsWith(".") &&
    !/[\u0000-\u0020\u007f~^:?*\[\\]/u.test(ref) &&
    ref.split("/").every((part) => part && !part.startsWith(".") && !part.endsWith(".lock"));
}

function gitEnv(): NodeJS.ProcessEnv {
  // Do not let inherited Git variables redirect the checkout, rewrite history, or enable a fetch.
  return {
    ...Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.toUpperCase().startsWith("GIT_"))),
    GIT_CONFIG_GLOBAL: devNull, GIT_CONFIG_NOSYSTEM: "1", GIT_GRAFT_FILE: devNull,
    GIT_NO_REPLACE_OBJECTS: "1", GIT_NO_LAZY_FETCH: "1", GIT_ALLOW_PROTOCOL: "",
    GIT_OPTIONAL_LOCKS: "0", GIT_ATTR_NOSYSTEM: "1", GIT_LITERAL_PATHSPECS: "1",
  };
}

function git(root: string, args: string[], maxBuffer: number, failure: string, omitLarge = false) {
  return runBounded("git", ["--no-pager", "-c", `core.attributesFile=${devNull}`, "-c", "core.quotePath=true", ...args],
    root, GIT_TIMEOUT, maxBuffer, failure, { env: gitEnv(), omitLarge });
}

function text(data: Buffer | undefined): string | undefined {
  return utf8Text(data);
}

async function checkoutRoot(root: string): Promise<string> {
  const failure = "Fastforward requires the pinned Git checkout root.";
  if (!absolutePath(root)) throw new Error(failure);
  const canonical = await realpath(root).catch(() => { throw new Error(failure); });
  if (text(await git(canonical, ["rev-parse", "--show-toplevel"], 16 * 1024, failure))?.replace(/\n$/, "") !== canonical) {
    throw new Error(failure);
  }
  return canonical;
}

async function checkDatabase(db: string) {
  await checkLocalDatabase(db, "Fastforward");
}

async function branchHead(root: string, ref: string, failure: string): Promise<string> {
  const head = text(await git(root, ["show-ref", "--verify", "--hash", "--", ref], 4096, failure))?.trim();
  if (!head || !SHA.test(head) || text(await git(root, ["cat-file", "-t", head], 4096, failure))?.trim() !== "commit") {
    throw new Error(failure);
  }
  return head;
}

export async function startCapture(root: string, db: string): Promise<Capture> {
  root = await checkoutRoot(root);
  await checkDatabase(db);
  const failure = "Fastforward requires an attached local Git branch with a commit.";
  const ref = text(await git(root, ["symbolic-ref", "--quiet", "--no-recurse", "HEAD"], 4096, failure))?.trim() ?? "";
  if (!ref.startsWith("refs/heads/")) throw new Error(failure);
  const head = await branchHead(root, ref, failure);
  await git(root, [`--attr-source=${head}`, "rev-parse", "--is-inside-work-tree"], 4096,
    "Fastforward requires a Git version that supports --attr-source.");
  return { root, ref, head, db };
}

const SENSITIVE_COMPONENT = /^(?:\.env(?:[._-].*)?|\.envrc|\.ssh|\.gnupg|\.aws|\.kube|\.docker|\.netrc|\.npmrc|\.pypirc|\.git-credentials|\.gitconfig|id_(?:rsa|dsa|ecdsa|ed25519)(?:\..*)?|.*\.(?:key|pem|pfx|p12|pkcs12|jks|keystore|kdbx|asc|tfstate)(?:\..*)?)$|(?:^|[._-])(?:secrets?|credentials?|passwords?|tokens?|private[-_]?keys?|service[-_]?accounts?)(?:[._-]|$)/iu;
const SECRET_TEXT = /-----BEGIN [^-\r\n]*(?:PRIVATE KEY|PGP PRIVATE KEY BLOCK)-----|\b(?:gh[pousr]_\w{12,}|github_pat_\w{12,}|(?:AKIA|ASIA)[A-Z0-9]{16}|(?:xox[baprs]|sk(?:_live|_test)?)[_-][\w-]{12,}|AIza[\w-]{20,}|eyJ[\w-]+\.eyJ[\w-]+\.[\w-]+)\b|\b(?:bearer|authorization:\s*basic)\s+[\w+/=.-]{6,}|:\/\/[^\s/@]+:[^\s/@]+@|(?:pass(?:word|wd|phrase)|pwd|secret|token|(?:api|access|private)[-_ .]?key|credentials?)[\w.-]*["']?[ \t]*[:=][ \t]*["']?[^\s"'`,;\]}]/iu;
const UNSAFE_TEXT = /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f\p{Cf}]/u;

function safeText(data: Buffer | undefined, label: string): string {
  if (!data) return `[${label} omitted: over byte limit]`;
  const value = text(data);
  if (value === undefined || UNSAFE_TEXT.test(value)) return `[${label} omitted: not safe UTF-8 text]`;
  if (SECRET_TEXT.test(value)) return `[${label} omitted: possible secret]`;
  return value.replace(/\n+$/, "") || `(no ${label.toLowerCase()})`;
}

async function commitRecord(root: string, sha: string, parents: string[], scope: Scope): Promise<string> {
  const failure = "Fastforward could not read commit content from the pinned checkout.";
  const message = safeText(await git(root, ["show", "-s", "--no-notes", "--no-show-signature", "--encoding=UTF-8", "--format=%B", sha, "--"],
    MAX_MESSAGE, failure, true), "Message");
  const diff = ["diff", ...DIFF_FLAGS, `-O${devNull}`];
  const pathBytes = await git(root, [...diff, "--name-only", "-z", parents[0], sha, "--"], MAX_PATH_BYTES, failure, true);
  const pathText = text(pathBytes);
  const paths = pathText === "" ? [] : pathText?.endsWith("\0") ? pathText.slice(0, -1).split("\0") : undefined;
  let files: string;
  let patch: string;
  if (!paths || paths.length > MAX_PATHS) {
    files = `[Changed files omitted: ${!pathBytes || paths ? "over file-list limit" : "not safe UTF-8 paths"}]`;
    patch = "[Patch omitted: no complete safe file list]";
  } else {
    const safePaths = paths.filter((path) => !/[\p{Cc}\p{Cf}]/u.test(path) && !SECRET_TEXT.test(path) &&
      !path.split("/").some((component) => SENSITIVE_COMPONENT.test(component)));
    const omitted = paths.length - safePaths.length;
    files = [...safePaths.map((path) => JSON.stringify(path)),
      ...(omitted ? [`[${omitted} sensitive or unsafe path(s) omitted]`] : [])].join("\n") || "(no changed files)";
    patch = safePaths.length
      ? safeText(await git(root, [`--attr-source=${sha}`, "-c", "diff.suppressBlankEmpty=false", ...diff, "--patch", "--no-color", "--full-index",
        "--src-prefix=a/", "--dst-prefix=b/", "--line-prefix=", "--submodule=short", "--no-indent-heuristic",
        "--diff-algorithm=myers", "--unified=3", "--inter-hunk-context=0", "--output-indicator-new=+",
        "--output-indicator-old=-", "--output-indicator-context= ", parents[0], sha, "--", ...safePaths], MAX_PATCH, failure, true), "Patch")
      : (omitted ? "[Patch omitted: all paths excluded]" : "(no patch)");
  }
  return `Repository UUID: ${scope.uuid}\nCommit: ${sha}\nParents: ${parents.join(" ")}\n\nMessage:\n${message}\n\nChanged files:\n${files}\n\nFirst-parent patch:\n${patch}`;
}

async function mcp(command: string, capture: Capture, requests: { method: string; params?: JsonObject }[]): Promise<JsonObject[]> {
  const verifyClient = requests.some((request) => request.method === "initialize") ? ACTOR : undefined;
  const calls = verifyClient ? [] : requests.filter((request) => request.method === "tools/call")
    .map((request) => request.params as { name: string; arguments: JsonObject });
  return callLocalTools({ command, cwd: capture.root, db: capture.db, operation: "Fastforward" }, calls, verifyClient);
}

async function addRecord(command: string, capture: Capture, scope: Scope, content: string): Promise<boolean> {
  const args = { wing: scope.wing, room: ROOM, source_file: scope.source, content, added_by: ACTOR };
  const [payload] = await mcp(command, capture, [{ method: "tools/call", params: { name: "aimem_add_drawer", arguments: args } }]);
  if (!payload) throw new Error("Fastforward received an invalid local AiMem tool response.");
  const matches = (drawer: unknown) => object(drawer) && typeof drawer.id === "string" && !!drawer.id &&
    Object.entries(args).every(([key, value]) => drawer[key] === value);
  if (payload.added === true && payload.duplicate === false && payload.embedding_stored === false && matches(payload.drawer)) return true;
  if (payload.added === false && payload.duplicate === true && object(payload.matches) && payload.matches.is_duplicate === true &&
      Array.isArray(payload.matches.exact_matches) && payload.matches.exact_matches.some(matches)) return false;
  throw new Error("Fastforward could not confirm an added drawer or an exact duplicate in the pinned project.");
}

export async function captureCommits(command: string, capture: Capture, scope: Scope):
Promise<{ head: string; recorded: number; more: boolean }> {
  if (!isCapture(capture) || await checkoutRoot(capture.root) !== capture.root) throw new Error("Invalid fastforward capture settings.");
  const { root, ref, head } = capture;
  const target = await branchHead(root, ref, "Fastforward cannot read the pinned local Git branch.");
  if (target === head) return { head, recorded: 0, more: false };
  const history = text(await git(root, ["rev-list", "--first-parent", "--reverse", `--max-count=${MAX_HISTORY + 1}`,
    `${head}..${target}`, "--"], (MAX_HISTORY + 1) * 65, HISTORY_ERROR))?.trim();
  const commits = history?.split("\n") ?? [];
  if (commits.length > MAX_HISTORY) throw new Error("Fastforward history exceeds the 4096-commit verification limit. No commits were captured.");
  if (commits.at(-1) !== target || !commits.every((sha) => SHA.test(sha))) throw new Error(HISTORY_ERROR);

  const batch = commits.slice(0, MAX_BATCH);
  const records: string[] = [];
  let previous = head;
  for (const sha of batch) {
    const parents = text(await git(root, ["show", "-s", "--no-notes", "--no-show-signature", "--format=%P", sha, "--"],
      16 * 1024, HISTORY_ERROR))?.trim().split(" ");
    // A cursor reachable only via a merge's other parents is not a valid baseline.
    if (parents?.[0] !== previous || !parents.every((parent) => SHA.test(parent))) throw new Error(HISTORY_ERROR);
    records.push(await commitRecord(root, sha, parents, scope));
    previous = sha;
  }

  await mcp(command, capture, [
    { method: "initialize", params: { protocolVersion: "2024-11-05", capabilities: {}, clientInfo: { name: ACTOR, version: "1" } } },
    { method: "tools/call", params: { name: "aimem_status", arguments: {} } },
  ]);
  let recorded = 0;
  for (const content of records) if (await addRecord(command, capture, scope, content)) recorded++;
  return { head: previous, recorded, more: commits.length > batch.length };
}
