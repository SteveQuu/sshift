import type { PlatformKind } from "@/types/models";

export interface ProfilePrefill {
  keyId: string;
  keyPath: string;
  platform?: PlatformKind;
  hostname?: string;
  email?: string;
  accountTag?: string;
  scene?: string;
  numericSuffix?: string;
}

const KNOWN_SCENES = new Set(["personal", "work", "company", "client", "oss"]);
const KNOWN_ALGOS = new Set(["ed25519", "rsa", "ecdsa", "dsa"]);

/** Extract scene / platform / accountTag hints from an SSH key filename (e.g. `id_ed25519_personal_github_alice`). */
export function buildPrefillFromKey(key: {
  id: string;
  filename: string;
  displayPath: string;
  comment?: string;
}): ProfilePrefill {
  const rawTokens = key.filename
    .trim()
    .split(/[_-]+/)
    .filter(Boolean);

  let idx = 0;
  if (rawTokens[idx]?.toLowerCase() === "id") idx++;
  if (rawTokens[idx] && KNOWN_ALGOS.has(rawTokens[idx].toLowerCase())) idx++;

  const rest = rawTokens.slice(idx);
  if (rest.length > 1 && /^20\d{6}$/.test(rest[rest.length - 1])) {
    rest.pop();
  }

  let scene: string | undefined;
  let platform: PlatformKind = "custom";
  let hostname: string | undefined;
  const remaining: string[] = [];

  for (const tok of rest) {
    const low = tok.toLowerCase();
    if (!scene && KNOWN_SCENES.has(low)) {
      scene = low;
      continue;
    }
    if (platform === "custom" && !hostname) {
      if (low === "github" || low === "gitlab" || low === "gitee" || low === "bitbucket") {
        platform = low;
        continue;
      }
      if (low === "codeup") {
        hostname = "codeup.aliyun.com";
        continue;
      }
    }
    remaining.push(tok);
  }

  if (platform === "custom" && !hostname) {
    const lowAll = key.filename.toLowerCase();
    if (lowAll.includes("github")) platform = "github";
    else if (lowAll.includes("gitlab")) platform = "gitlab";
    else if (lowAll.includes("gitee")) platform = "gitee";
    else if (lowAll.includes("bitbucket")) platform = "bitbucket";
    else if (lowAll.includes("codeup")) hostname = "codeup.aliyun.com";
  }

  let accountTag: string | undefined;
  let numericSuffix: string | undefined;
  if (remaining.length === 1 && /^\d+$/.test(remaining[0])) {
    numericSuffix = remaining[0];
  } else if (remaining.length > 0) {
    accountTag = remaining.join("-");
  }

  return {
    keyId: key.id,
    keyPath: key.displayPath,
    platform,
    hostname,
    email: key.comment?.includes("@") ? key.comment.trim() : undefined,
    accountTag,
    scene,
    numericSuffix,
  };
}
