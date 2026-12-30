const PRIVATE_PATH_COMPONENT = /^(?:\.env(?:[._-].*)?|\.envrc|\.ssh|\.gnupg|\.aws|\.kube|\.docker|\.netrc|\.npmrc|\.pypirc|\.git-credentials|\.gitconfig|id_(?:rsa|dsa|ecdsa|ed25519)(?:\..*)?|.*\.(?:key|pem|pfx|p12|pkcs12|jks|keystore|kdbx|asc|tfstate)(?:\..*)?)$/iu;
const ARCHIVE_PATH_COMPONENT = /(?:^|[._-])(?:secrets?|credentials?|passwords?|tokens?|private[-_]?keys?|service[-_]?accounts?)(?:[._-]|$)/iu;
const SECRET_MARKER = /-----(?:BEGIN|END) [^-\r\n]*PRIVATE KEY(?: BLOCK)?-----|(?:gh[pousr]_\w{12,}|github_pat_\w{12,}|(?:AKIA|ASIA)[A-Z0-9]{16}|(?:xox[baprs]|glpat)[_-][\w-]{12,}|\b(?:sk(?:_live|_test)?|npm)[_-][\w-]{12,}|AIza[\w-]{20,}|eyJ[\w-]+\.eyJ[\w-]+\.[\w-]+)|\b(?:bearer|authorization:\s*basic)\s+[\w+/=.-]{6,}|:\/\/[^\s/@]+:[^\s/@]+@/iu;
const CREDENTIAL_FLAG = /(?:^|\s)--(?:pass(?:word|wd|phrase)|secret|token|(?:api|access|private)[-_]key|credentials?)[ \t]+(?:"[^"\r\n]|'[^'\r\n]|[^\s"'`<])/iu;
const CREDENTIAL_FIELD = /\b(?:[\w.-]{0,64}(?:pass(?:word|wd|phrase)|secret|token|(?:api|access|private)[-_ .]?key|credentials?)|pwd)["']?[ \t]*([:=])\s*(?![=:>])(?:await[ \t]+(?=[\w.]+\())?(?:["'`]([^"'`\r\n]+)|([^\s"'`,;\]}]+))/giu;
const CODE_REFERENCE = /^(?:[\w.]+\(|(?:process\.env|os\.environ)(?:[.\[]|$)|\$\{?[a-z_])/iu;
const TYPE_NAME = /^(?:string|boolean|number|unknown|undefined|null|never|any|void)\??$/u;
const ARCHIVE_ASSIGNMENT = /(?:pass(?:word|wd|phrase)|pwd|secret|token|(?:api|access|private)[-_ .]?key|credentials?)[\w.-]*["']?[ \t]*[:=][ \t]*["']?[^\s"'`,;\]}]/iu;

export const unsafeText = /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f\p{Cf}]/u;
export const sensitiveTextLimit = 64 * 1024;

function containsSecret(text: string): boolean {
  if (SECRET_MARKER.test(text) || CREDENTIAL_FLAG.test(text)) return true;
  for (const [, separator, quoted, bare] of text.matchAll(CREDENTIAL_FIELD)) {
    if (quoted || (bare && !CODE_REFERENCE.test(bare) && !(separator === ":" && TYPE_NAME.test(bare)))) return true;
  }
  return false;
}

export function isSafeMemoryText(text: string): boolean {
  // shortcut: omit instead of scanning oversized sources, upgrade only with a bounded streaming scanner.
  return text.length <= sensitiveTextLimit && !unsafeText.test(text) && !containsSecret(text);
}

export function containsArchiveSecret(text: string): boolean {
  return containsSecret(text) || ARCHIVE_ASSIGNMENT.test(text);
}

export function isSensitivePath(path: string, archive = false): boolean {
  return path.split(/[/\\]/).some((part) => PRIVATE_PATH_COMPONENT.test(part) || (archive && ARCHIVE_PATH_COMPONENT.test(part)));
}
