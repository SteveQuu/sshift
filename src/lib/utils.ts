import { clsx, type ClassValue } from "clsx";
import { twMerge } from "tailwind-merge";
import type {
  BackendError,
  ManagedConfig,
  MatchScope,
  PlatformKind,
  Profile,
  ScannedRepo,
  SshEndpoint,
  SshKeyMeta,
  SshTestResult,
} from "@/types/models";

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function hasRepoIssue(repo: ScannedRepo): boolean {
  return (
    repo.identitySource === "missing" ||
    repo.identitySource === "local_override" ||
    repo.hasConflict ||
    repo.sshIdentityMismatch
  );
}

export function quotePosixShellArg(value: string): string {
  if (!value) return "''";
  if (/^[A-Za-z0-9_./:@%+=,-]+$/.test(value)) return value;
  return `'${value.replace(/'/g, "'\\''")}'`;
}

function quotePosixKeyPath(rawPath: string): string {
  const trimmed = rawPath.trim();
  if (trimmed.startsWith("~/")) {
    return `~/${quotePosixShellArg(trimmed.slice(2))}`;
  }
  return quotePosixShellArg(trimmed);
}

export function buildSshCommandPreview(keyPath: string, port?: number | null): string {
  if (!keyPath.trim()) return "";
  return `ssh -i ${quotePosixKeyPath(keyPath)}${port && port !== 22 ? ` -p ${port}` : ""} -o IdentitiesOnly=yes`;
}

export const PROFILE_COLORS = [
  "#3b82f6", // Blue
  "#10b981", // Emerald
  "#8b5cf6", // Violet
  "#f59e0b", // Amber
  "#ef4444", // Rose/Red
  "#06b6d4", // Cyan
  "#ec4899", // Pink
  "#6366f1", // Indigo
] as const;

export interface PlatformPreset {
  kind: PlatformKind;
  label: string;
  hostname: string;
  port: number;
  user: string;
  keySettingsUrl: string;
  aliasPrefix: string;
}

export const PLATFORM_PRESETS: Record<PlatformKind, PlatformPreset> = {
  github: {
    kind: "github",
    label: "GitHub",
    hostname: "github.com",
    port: 22,
    user: "git",
    keySettingsUrl: "https://github.com/settings/ssh/new",
    aliasPrefix: "github",
  },
  gitlab: {
    kind: "gitlab",
    label: "GitLab",
    hostname: "gitlab.com",
    port: 22,
    user: "git",
    keySettingsUrl: "https://gitlab.com/-/user_settings/ssh_keys",
    aliasPrefix: "gitlab",
  },
  gitee: {
    kind: "gitee",
    label: "Gitee",
    hostname: "gitee.com",
    port: 22,
    user: "git",
    keySettingsUrl: "https://gitee.com/profile/sshkeys",
    aliasPrefix: "gitee",
  },
  bitbucket: {
    kind: "bitbucket",
    label: "Bitbucket",
    hostname: "bitbucket.org",
    port: 22,
    user: "git",
    keySettingsUrl: "https://bitbucket.org/account/settings/ssh-keys/",
    aliasPrefix: "bitbucket",
  },
  custom: {
    kind: "custom",
    label: "Self-Hosted",
    hostname: "",
    port: 22,
    user: "git",
    keySettingsUrl: "",
    aliasPrefix: "git",
  },
};

export function slugifyId(raw: string): string {
  const s = raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, "-")
    .replace(/-+/g, "-")
    .replace(/^-|-$/g, "");
  return s || "profile";
}

const RESERVED_SSH_FILENAMES = new Set([
  "config",
  "known_hosts",
  "known_hosts.old",
  "authorized_keys",
  "authorized_keys2",
  "environment",
  "rc",
  "moduli",
  ".ds_store",
  "readme",
  "readme.md",
]);

export type KeyFilenameError = "empty" | "invalid" | "reserved" | null;

const WINDOWS_RESERVED_FILENAMES = new Set([
  "con",
  "prn",
  "aux",
  "nul",
  "com1",
  "com2",
  "com3",
  "com4",
  "com5",
  "com6",
  "com7",
  "com8",
  "com9",
  "lpt1",
  "lpt2",
  "lpt3",
  "lpt4",
  "lpt5",
  "lpt6",
  "lpt7",
  "lpt8",
  "lpt9",
]);

/** Mirrors Rust `validate_safe_key_filename` for instant inline feedback. */
export function validateKeyFilename(raw: string): KeyFilenameError {
  const trimmed = raw.trim();
  if (!trimmed) return "empty";
  const lower = trimmed.toLowerCase();
  if (
    trimmed.includes("/") ||
    trimmed.includes("\\") ||
    trimmed.includes("..") ||
    trimmed.startsWith(".") ||
    trimmed.endsWith(".") ||
    lower.endsWith(".pub") ||
    /[\s":*?<>|\x00-\x1f\x7f]/.test(trimmed)
  ) {
    return "invalid";
  }
  const stem = lower.split(".")[0] ?? "";
  if (RESERVED_SSH_FILENAMES.has(lower) || WINDOWS_RESERVED_FILENAMES.has(stem)) {
    return "reserved";
  }
  return null;
}

/** Return a unique SSH key filename avoiding case-insensitive collisions on macOS/Windows. */
export function deduplicateKeyFilename(base: string, existingFilenames: string[]): string {
  const taken = new Set(existingFilenames.map((f) => f.trim().toLowerCase()));
  const clean = base.trim() || "id_ed25519";
  if (!taken.has(clean.toLowerCase()) && !RESERVED_SSH_FILENAMES.has(clean.toLowerCase())) {
    return clean;
  }
  const match = clean.match(/^(.+)_([2-9]|[1-9]\d)$/);
  const stem = match ? match[1] : clean;
  let n = match ? Number(match[2]) + 1 : 2;
  while (taken.has(`${stem}_${n}`.toLowerCase())) {
    n++;
  }
  return `${stem}_${n}`;
}

function endpointMergeSignature(ep: SshEndpoint): string {
  const host = ep.hostname.trim().toLowerCase();
  const port = ep.port || 22;
  const user = (ep.user.trim() || "git").toLowerCase();
  const normalizedKeyPath = ep.keyPath
    .trim()
    .replace(/\\/g, "/")
    .replace(/\/+/g, "/");
  const keyRef = (normalizedKeyPath || ep.keyId.trim()).toLowerCase();
  const jump = (ep.proxyJump ?? "").trim().toLowerCase();
  const proxy = (ep.proxyCommand ?? "").trim();
  return `${host}|${port}|${user}|${keyRef}|${jump}|${proxy}`;
}

/** Count how many redundant endpoints in a profile can be merged losslessly into another endpoint. */
export function countMergeableEndpoints(profile: Profile): number {
  if (profile.endpoints.length <= 1) return 0;
  const seen = new Set<string>();
  let redundant = 0;
  for (const ep of profile.endpoints) {
    if (!ep.hostname.trim()) continue;
    const sig = endpointMergeSignature(ep);
    if (seen.has(sig)) redundant++;
    else seen.add(sig);
  }
  return redundant;
}

/**
 * Losslessly merge endpoints pointing to the exact same (HostName, Port, User, Key, Proxy)
 * into a single OpenSSH `Host <hostname> <alias1> <alias2>` entry, remapping MatchScopes.
 */
export function mergeDuplicateEndpoints(profile: Profile): {
  profile: Profile;
  mergedCount: number;
} {
  const cloned = structuredClone(profile);
  if (cloned.endpoints.length <= 1) {
    return { profile: cloned, mergedCount: 0 };
  }

  const kept: SshEndpoint[] = [];
  const sigToTarget = new Map<string, SshEndpoint>();
  const idRemap = new Map<string, string>();
  let mergedCount = 0;

  for (const ep of cloned.endpoints) {
    const hn = ep.hostname.trim();
    if (!hn) {
      kept.push(ep);
      continue;
    }
    const sig = endpointMergeSignature(ep);
    const target = sigToTarget.get(sig);
    if (!target) {
      // Clean own aliases (dedup & omit hostname itself)
      const ownSeen = new Set<string>([hn.toLowerCase()]);
      ep.aliases = ep.aliases
        .map((a) => a.trim())
        .filter((a) => {
          if (!a) return false;
          const low = a.toLowerCase();
          if (ownSeen.has(low)) return false;
          ownSeen.add(low);
          return true;
        });
      sigToTarget.set(sig, ep);
      kept.push(ep);
    } else {
      mergedCount++;
      idRemap.set(ep.id, target.id);
      target.isDefaultHost = target.isDefaultHost || ep.isDefaultHost;
      target.identitiesOnly = target.identitiesOnly || ep.identitiesOnly;
      target.addKeysToAgent = target.addKeysToAgent || ep.addKeysToAgent;
      target.useKeychain = target.useKeychain || ep.useKeychain;
      if (target.platform === "custom" && ep.platform !== "custom") {
        target.platform = ep.platform;
      }
      if (!target.customKeySettingsUrl && ep.customKeySettingsUrl) {
        target.customKeySettingsUrl = ep.customKeySettingsUrl;
      }
      const seen = new Set<string>([
        target.hostname.trim().toLowerCase(),
        ...target.aliases.map((a) => a.trim().toLowerCase()),
      ]);
      for (const rawAlias of ep.aliases) {
        const clean = rawAlias.trim();
        if (clean && !seen.has(clean.toLowerCase())) {
          seen.add(clean.toLowerCase());
          target.aliases.push(clean);
        }
      }
    }
  }

  if (mergedCount === 0) {
    return { profile: cloned, mergedCount: 0 };
  }

  cloned.endpoints = kept;

  // Remap scopes that referenced merged endpoint IDs and drop exact/redundant duplicates
  const remappedScopes: MatchScope[] = cloned.scopes.map((sc) =>
    sc.endpointId && idRemap.has(sc.endpointId)
      ? { ...sc, endpointId: idRemap.get(sc.endpointId)! }
      : sc,
  );

  const uniqueScopes: MatchScope[] = [];
  const scopeSigs = new Set<string>();
  for (const sc of remappedScopes) {
    const vals = [...sc.values].map((v) => v.trim()).sort().join(",");
    const protos = [...sc.protocols].sort().join(",");
    const sSig = `${sc.endpointId ?? "*"}|${sc.kind}|${vals}|${protos}|${Boolean(sc.caseInsensitiveVariants)}|${Boolean(sc.autoRewriteUrl)}|${sc.enabled}`;
    if (scopeSigs.has(sSig)) continue;
    scopeSigs.add(sSig);
    uniqueScopes.push(sc);
  }

  // Drop redundant `alias_only` scopes already strictly covered by an enabled `all_host` on the same default-host endpoint
  const finalScopes = uniqueScopes.filter((sc) => {
    if (sc.kind !== "alias_only") return true;
    const ep = sc.endpointId ? kept.find((e) => e.id === sc.endpointId) : null;
    if (!ep || !ep.isDefaultHost) return true;
    const coveredByAllHost = uniqueScopes.some(
      (other) =>
        other.id !== sc.id &&
        other.enabled &&
        other.kind === "all_host" &&
        (other.endpointId === null || other.endpointId === sc.endpointId) &&
        sc.protocols.every((p) => other.protocols.includes(p)),
    );
    return !coveredByAllHost;
  });

  cloned.scopes = finalScopes;
  return { profile: cloned, mergedCount };
}

/** Mirrors Rust `normalize_gitdir_path`: trims quotes, normalizes `\` to `/`, appends `/` unless ending in `/` or `*`. */
export function normalizeGitdirPath(raw: string): string {
  const trimmed = raw.trim().replace(/^"+|"+$/g, "");
  if (!trimmed) return "";
  const slash = trimmed.replace(/\\/g, "/");
  return slash.endsWith("/") || slash.endsWith("*") ? slash : `${slash}/`;
}

function normalizeScopeValue(kind: MatchScope["kind"], raw: string): string {
  const s = raw.trim();
  if (!s) return "";
  if (kind === "gitdir") {
    return normalizeGitdirPath(s);
  }
  return s;
}

function scopeMergeSignature(sc: MatchScope): string {
  if (sc.kind === "gitdir") {
    return `gitdir|${sc.enabled}`;
  }
  const protos = [...sc.protocols].sort().join(",");
  return `${sc.kind}|${sc.endpointId ?? "*"}|${protos}|${sc.caseInsensitiveVariants}|${Boolean(sc.autoRewriteUrl)}|${sc.enabled}`;
}

/** Count how many same-type compatible scopes can be grouped into a single MatchScope card losslessly. */
export function countMergeableScopes(profile: Profile): number {
  if (profile.scopes.length <= 1) return 0;
  const seen = new Set<string>();
  let redundant = 0;
  for (const sc of profile.scopes) {
    const sig = scopeMergeSignature(sc);
    if (seen.has(sig)) redundant++;
    else seen.add(sig);
  }
  return redundant;
}

/** Losslessly merge compatible same-kind scopes (e.g. multiple `gitdir` cards -> 1 card with multiple paths). */
export function mergeCompatibleScopes(profile: Profile): {
  profile: Profile;
  mergedCount: number;
} {
  const cloned = structuredClone(profile);
  if (cloned.scopes.length <= 1) {
    return { profile: cloned, mergedCount: 0 };
  }

  const kept: MatchScope[] = [];
  const sigToTarget = new Map<string, MatchScope>();
  let mergedCount = 0;

  for (const sc of cloned.scopes) {
    const sig = scopeMergeSignature(sc);
    const target = sigToTarget.get(sig);
    if (!target) {
      const seenVals = new Set<string>();
      sc.values = sc.values
        .map((v) => normalizeScopeValue(sc.kind, v))
        .filter((v) => {
          if (!v) return false;
          const key = sc.kind === "gitdir" ? v.toLowerCase() : v;
          if (seenVals.has(key)) return false;
          seenVals.add(key);
          return true;
        });
      sigToTarget.set(sig, sc);
      kept.push(sc);
    } else {
      mergedCount++;
      const seenVals = new Set<string>(
        target.values.map((v) => (target.kind === "gitdir" ? v.toLowerCase() : v)),
      );
      for (const raw of sc.values) {
        const val = normalizeScopeValue(target.kind, raw);
        if (!val) continue;
        const key = target.kind === "gitdir" ? val.toLowerCase() : val;
        if (!seenVals.has(key)) {
          seenVals.add(key);
          target.values.push(val);
        }
      }
    }
  }

  cloned.scopes = kept;
  return { profile: cloned, mergedCount };
}

export function uid(prefix: string): string {
  return `${prefix}-${Math.random().toString(36).slice(2, 9)}`;
}

export async function copyToClipboard(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    try {
      const ta = document.createElement("textarea");
      ta.value = text;
      ta.style.position = "fixed";
      ta.style.opacity = "0";
      document.body.appendChild(ta);
      ta.select();
      const copied = document.execCommand("copy");
      document.body.removeChild(ta);
      return Boolean(copied);
    } catch {
      return false;
    }
  }
}

export async function openExternalUrl(url: string): Promise<void> {
  if (!url) return;
  if (isTauriRuntime()) {
    const { openUrl } = await import("@tauri-apps/plugin-opener");
    await openUrl(url);
  } else {
    window.open(url, "_blank", "noopener,noreferrer");
  }
}

export async function pickDirectory(title?: string): Promise<string | null> {
  if (!isTauriRuntime()) {
    return window.prompt(title || "Directory path", "~/projects/") || null;
  }
  const { open } = await import("@tauri-apps/plugin-dialog");
  const selected = await open({
    directory: true,
    multiple: false,
    title,
  });
  return typeof selected === "string" ? selected : null;
}

export async function pickSaveJsonFile(defaultName: string, title?: string): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  const { save } = await import("@tauri-apps/plugin-dialog");
  const selected = await save({
    title,
    defaultPath: defaultName,
    filters: [{ name: "JSON", extensions: ["json"] }],
  });
  return typeof selected === "string" ? selected : null;
}

export async function pickOpenJsonFile(title?: string): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  const { open } = await import("@tauri-apps/plugin-dialog");
  const selected = await open({
    title,
    multiple: false,
    directory: false,
    filters: [{ name: "JSON", extensions: ["json"] }],
  });
  return typeof selected === "string" ? selected : null;
}

export async function pickOpenAnyFile(title?: string): Promise<string | null> {
  if (!isTauriRuntime()) {
    return window.prompt(title || "Private key file path", "~/Downloads/id_ed25519") || null;
  }
  const { open } = await import("@tauri-apps/plugin-dialog");
  const selected = await open({
    title,
    multiple: false,
    directory: false,
  });
  return typeof selected === "string" ? selected : null;
}

export function parseBackendError(err: unknown): BackendError {
  if (typeof err === "object" && err !== null) {
    const rec = err as Record<string, unknown>;
    if (typeof rec.message === "string") {
      return {
        code: typeof rec.code === "string" ? rec.code : undefined,
        message: rec.message,
      };
    }
  }
  if (typeof err === "string") {
    return { message: err };
  }
  return { message: String(err) };
}

export function formatTime(iso: string | null | undefined, zh: boolean): string {
  if (!iso) return zh ? "从未" : "Never";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString(zh ? "zh-CN" : "en-US", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  });
}

export function formatRelativeTime(iso: string | null | undefined, zh: boolean): string {
  if (!iso) return zh ? "未测试" : "Untested";
  const diffSec = Math.floor((Date.now() - new Date(iso).getTime()) / 1000);
  if (diffSec < 10) return zh ? "刚刚" : "Just now";
  if (diffSec < 60) return zh ? `${diffSec} 秒前` : `${diffSec}s ago`;
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return zh ? `${diffMin} 分钟前` : `${diffMin}m ago`;
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return zh ? `${diffHr} 小时前` : `${diffHr}h ago`;
  return formatTime(iso, zh);
}

/** True when a key is bound to or declared for SSH hosts (and not bound to Git profiles). */
export function isSshHostPreferredKey(k: SshKeyMeta): boolean {
  if (k.referencedBy.length > 0) return false;
  return (
    k.hostReferences.length > 0 ||
    k.declaredPurpose === "ssh_host" ||
    k.externalHostReferences.length > 0
  );
}

/** True when a key is bound to or declared for Git profiles (and not bound to SSH hosts). */
export function isGitPreferredKey(k: SshKeyMeta): boolean {
  if (k.hostReferences.length > 0) return false;
  return k.referencedBy.length > 0 || k.declaredPurpose === "git";
}

/** True when a key is referenced anywhere (Git profile, managed SSH host, or external ~/.ssh/config). */
export function isKeyReferencedAnywhere(k: SshKeyMeta): boolean {
  return (
    k.referencedBy.length > 0 ||
    k.hostReferences.length > 0 ||
    k.externalHostReferences.length > 0
  );
}

/**
 * True when an endpoint (along with its profile's enabled state and routing strategy)
 * matches what is currently committed on disk.
 */
export function isEndpointSynced(
  committedProfiles: Profile[],
  profile: Profile,
  ep: SshEndpoint,
): boolean {
  const cp = committedProfiles.find((p) => p.id === profile.id);
  if (!cp || cp.enabled !== profile.enabled || cp.routeStrategy !== profile.routeStrategy) {
    return false;
  }
  const cep = cp.endpoints.find((e) => e.id === ep.id);
  if (!cep) return false;
  return (
    cep.hostname === ep.hostname &&
    cep.port === ep.port &&
    cep.user === ep.user &&
    cep.keyPath === ep.keyPath &&
    cep.isDefaultHost === ep.isDefaultHost &&
    cep.identitiesOnly === ep.identitiesOnly &&
    cep.useKeychain === ep.useKeychain &&
    cep.addKeysToAgent === ep.addKeysToAgent &&
    (cep.proxyJump ?? "") === (ep.proxyJump ?? "") &&
    (cep.proxyCommand ?? "") === (ep.proxyCommand ?? "") &&
    cep.aliases.length === ep.aliases.length &&
    cep.aliases.every((a, i) => a === ep.aliases[i])
  );
}

/** Normalize a key path for cross-platform path comparisons (without reducing to basename). */
export function normalizeKeyPathForCompare(raw: string): string {
  const trimmed = raw.trim().replace(/^"+|"+$/g, "");
  if (!trimmed) return "";
  let normalized = trimmed.replace(/\\/g, "/").replace(/\/+/g, "/");
  if (normalized.startsWith("$HOME/")) {
    normalized = `~/${normalized.slice(6)}`;
  } else if (normalized.startsWith("${HOME}/")) {
    normalized = `~/${normalized.slice(8)}`;
  } else if (normalized.toLowerCase().startsWith("%userprofile%/")) {
    normalized = `~/${normalized.slice(14)}`;
  }
  return normalized;
}

/**
 * True when an endpoint/host key reference points to `key`.
 * Only matches `keyId` when `keyPath` is empty so external paths like `/opt/corp/id_ed25519`
 * never collide with `~/.ssh/id_ed25519` by basename.
 */
export function keyRefMatchesKey(
  key: Pick<SshKeyMeta, "id" | "path" | "displayPath">,
  keyId: string | null | undefined,
  keyPath: string | null | undefined,
  opts?: { caseInsensitive?: boolean; homeDir?: string | null },
): boolean {
  const caseInsensitive = opts?.caseInsensitive ?? false;
  const norm = (v: string) => {
    const p = normalizeKeyPathForCompare(v);
    return caseInsensitive ? p.toLowerCase() : p;
  };
  const normKeyPath = normalizeKeyPathForCompare(keyPath ?? "");
  if (normKeyPath) {
    const candidates = new Set<string>([norm(key.displayPath), norm(key.path)]);
    const home = opts?.homeDir
      ? normalizeKeyPathForCompare(opts.homeDir).replace(/\/+$/, "")
      : "";
    if (home) {
      const kPathNorm = normalizeKeyPathForCompare(key.path);
      const kPathCmp = caseInsensitive ? kPathNorm.toLowerCase() : kPathNorm;
      const homeCmp = caseInsensitive ? home.toLowerCase() : home;
      if (kPathCmp.startsWith(`${homeCmp}/`)) {
        candidates.add(norm(`~/${kPathNorm.slice(home.length + 1)}`));
      }
      if (normKeyPath.startsWith("~/")) {
        const expanded = norm(`${home}/${normKeyPath.slice(2)}`);
        if (candidates.has(expanded)) return true;
      }
    }
    return candidates.has(norm(normKeyPath));
  }
  const cleanId = (keyId ?? "").trim();
  if (!cleanId) return false;
  return caseInsensitive
    ? key.id.toLowerCase() === cleanId.toLowerCase()
    : key.id === cleanId;
}

/** Resolve an endpoint/host's `(keyId, keyPath)` against scanned `~/.ssh` keys without basename collisions. */
export function matchSshKeyMeta(
  keys: SshKeyMeta[],
  keyId: string | null | undefined,
  keyPath: string | null | undefined,
  opts?: { os?: string | null; homeDir?: string | null },
): SshKeyMeta | undefined {
  const exact = keys.find((k) =>
    keyRefMatchesKey(k, keyId, keyPath, { caseInsensitive: false, homeDir: opts?.homeDir }),
  );
  if (exact) return exact;
  if (opts?.os && opts.os.toLowerCase() === "linux") return undefined;
  return keys.find((k) =>
    keyRefMatchesKey(k, keyId, keyPath, { caseInsensitive: true, homeDir: opts?.homeDir }),
  );
}

/** Mirrors Rust `effective_default_fallback_profile`: ignores disabled profiles. */
export function effectiveDefaultFallbackProfile(config: ManagedConfig): Profile | null {
  if (config.defaultProfileId) {
    const found = config.profiles.find(
      (p) => p.id === config.defaultProfileId && p.enabled,
    );
    if (found) return found;
  }
  return config.profiles.find((p) => p.enabled) ?? null;
}

function scopeCaseVariants(value: string, includeVariants: boolean): string[] {
  const trimmed = value.trim().replace(/^\/+|\/+$/g, "");
  if (!trimmed) return [];
  const out = [trimmed];
  if (includeVariants) {
    const lower = trimmed.toLowerCase();
    if (lower !== trimmed) out.push(lower);
  }
  return out;
}

/**
 * Mirrors Rust `collect_instead_of_entries`: returns true ONLY when `rawUrl` actually matches
 * a `url.<to>.insteadOf = <from>` prefix generated for `(profile, ep)`.
 */
export function matchesEndpointInsteadOf(
  rawUrl: string,
  profile: Profile | null | undefined,
  ep: SshEndpoint | null | undefined,
): boolean {
  const url = rawUrl.trim();
  if (!url || !profile || !profile.enabled || !ep) return false;
  const hn = ep.hostname.trim();
  if (!hn) return false;
  const alias = ep.aliases
    .map((a) => a.trim())
    .find((a) => Boolean(a) && a.toLowerCase() !== hn.toLowerCase());
  if (!alias) return false;
  const user = ep.user.trim() || "git";

  for (const sc of profile.scopes) {
    if (!sc.enabled || !sc.autoRewriteUrl) continue;
    if (sc.kind !== "owner_group" && sc.kind !== "single_repo") continue;
    if (sc.endpointId !== null && sc.endpointId !== ep.id) continue;
    const hasSsh = sc.protocols.includes("ssh");
    const hasScp = sc.protocols.includes("scp");
    if (!hasSsh && !hasScp) continue;

    for (const rawVal of sc.values) {
      const stripped = rawVal.trim().replace(/^\/+|\/+$/g, "");
      const cleaned =
        sc.kind === "single_repo" ? stripped.replace(/\.git$/, "") : stripped;
      for (const val of scopeCaseVariants(cleaned, sc.caseInsensitiveVariants)) {
        if (sc.kind === "owner_group") {
          if (hasScp && url.startsWith(`${user}@${hn}:${val}/`)) {
            return true;
          }
          if (hasSsh) {
            const from =
              ep.port && ep.port !== 22
                ? `ssh://${user}@${hn}:${ep.port}/${val}/`
                : `ssh://${user}@${hn}/${val}/`;
            if (url.startsWith(from)) return true;
          }
        } else {
          if (hasScp && url.startsWith(`${user}@${hn}:${val}.git`)) {
            return true;
          }
          if (hasSsh) {
            const from =
              ep.port && ep.port !== 22
                ? `ssh://${user}@${hn}:${ep.port}/${val}.git`
                : `ssh://${user}@${hn}/${val}.git`;
            if (url.startsWith(from)) return true;
          }
        }
      }
    }
  }
  return false;
}

/** Quote a shell argument only when it contains whitespace or shell metacharacters. */
function quoteShellArg(arg: string): string {
  if (/^[A-Za-z0-9_./:@~-]+$/.test(arg)) return arg;
  if (arg.startsWith("~/")) {
    const rest = arg.slice(2).replace(/(["\\$`])/g, "\\$1");
    return `~/"${rest}"`;
  }
  return `"${arg.replace(/(["\\$`])/g, "\\$1")}"`;
}

/**
 * Build a portable standalone `ssh` login command (independent of ~/.ssh/config aliases).
 * When `hostname` is omitted, produces `ssh -i <key> root@` so pasting into a terminal
 * lets the user type the IP/host and press Enter immediately.
 */
export function buildSshDirectLoginCmd(opts: {
  keyPath?: string | null;
  user?: string | null;
  hostname?: string | null;
  port?: number | null;
  proxyJump?: string | null;
}): string {
  const parts = ["ssh"];
  const key = opts.keyPath?.trim();
  if (key) {
    parts.push("-i", quoteShellArg(key));
  }
  if (opts.port && opts.port !== 22) {
    parts.push("-p", String(opts.port));
  }
  const jump = opts.proxyJump?.trim();
  if (jump) {
    parts.push("-J", quoteShellArg(jump));
  }
  const user = opts.user?.trim() || "root";
  const host = opts.hostname?.trim();
  parts.push(host ? quoteShellArg(`${user}@${host}`) : `${quoteShellArg(user)}@`);
  return parts.join(" ");
}

/** Build a portable `ssh-copy-id` command to deploy a public key to a remote server. */
export function buildSshCopyIdCmd(opts: {
  pubPath: string;
  user?: string | null;
  hostname?: string | null;
  port?: number | null;
}): string {
  const parts = ["ssh-copy-id", "-i", quoteShellArg(opts.pubPath.trim())];
  if (opts.port && opts.port !== 22) {
    parts.push("-p", String(opts.port));
  }
  const user = opts.user?.trim() || "root";
  const host = opts.hostname?.trim();
  parts.push(host ? quoteShellArg(`${user}@${host}`) : `${quoteShellArg(user)}@<server-ip>`);
  return parts.join(" ");
}

export type SshDiagnosisKind =
  | "host_key_changed"
  | "host_key_unknown"
  | "bad_permissions"
  | "permission_denied"
  | "connection_refused"
  | "timed_out"
  | "dns_failed";

export interface SshTestDiagnosis {
  kind: SshDiagnosisKind;
  fingerprint: string | null;
  offendingHost: string | null;
  offendingLine: number | null;
}

/**
 * Classify a failed `SshTestResult` into an actionable diagnosis so the test terminal
 * can show plain-language guidance and safe 1-click remediation (e.g. reset known_hosts,
 * fix 0600 permissions, or copy public key / ssh-copy-id command).
 */
export function diagnoseSshTestResult(
  result: SshTestResult | null | undefined,
): SshTestDiagnosis | null {
  if (!result || result.success) return null;
  const raw = (result.rawOutput || "").trim();
  const summary = (result.summary || "").trim();
  const text = `${raw}\n${summary}`;

  const fpMatch = text.match(/SHA256:[A-Za-z0-9+/=]+/);
  const fingerprint = fpMatch ? fpMatch[0] : null;
  const lineMatch = text.match(/offending\s+[A-Za-z0-9-]+\s+key\s+in\s+.+?:(\d+)/i);
  const offendingLine = lineMatch ? Number.parseInt(lineMatch[1], 10) : null;

  // 1. Changed host key (OS reinstall / host key rotation / MITM) — check before generic host key failure
  if (
    /remote host identification has changed/i.test(text) ||
    /host key for\s+[^\s]+\s+has changed/i.test(text) ||
    /known_hosts mismatch/i.test(text) ||
    /host key changed/i.test(text)
  ) {
    const hostMatch = text.match(/host key for\s+([^\s]+)\s+has changed/i);
    const offendingHost = hostMatch ? hostMatch[1].replace(/[.,;]+$/, "") : null;
    return {
      kind: "host_key_changed",
      fingerprint,
      offendingHost,
      offendingLine: Number.isFinite(offendingLine) ? offendingLine : null,
    };
  }

  // 2. First-time unknown host key (e.g. under Read-Only Mode strict checking)
  if (
    /no\s+[A-Za-z0-9-]+\s+host key is known for/i.test(text) ||
    /host key verification failed/i.test(text) ||
    /host key not verified yet/i.test(text)
  ) {
    const hostMatch = text.match(/no\s+[A-Za-z0-9-]+\s+host key is known for\s+([^\s]+)/i);
    const offendingHost = hostMatch ? hostMatch[1].replace(/[.,;]+$/, "") : null;
    return {
      kind: "host_key_unknown",
      fingerprint,
      offendingHost,
      offendingLine: null,
    };
  }

  // 3. Private key permissions too open — check BEFORE permission denied since OpenSSH emits both
  if (
    /bad permissions/i.test(text) ||
    /unprotected private key file/i.test(text) ||
    /permissions\s+[0-7]{3,4}\s+for\s+.+?\s+are too open/i.test(text) ||
    /private key permissions are too open/i.test(text)
  ) {
    return {
      kind: "bad_permissions",
      fingerprint: null,
      offendingHost: null,
      offendingLine: null,
    };
  }

  // 4. Authentication rejected (public key not authorized / wrong username / passphrase not in agent)
  if (/permission denied/i.test(text)) {
    return {
      kind: "permission_denied",
      fingerprint: null,
      offendingHost: null,
      offendingLine: null,
    };
  }

  // 5. Network / port / DNS issues
  if (/connection refused/i.test(text)) {
    return {
      kind: "connection_refused",
      fingerprint: null,
      offendingHost: null,
      offendingLine: null,
    };
  }

  if (/timed out/i.test(text)) {
    return {
      kind: "timed_out",
      fingerprint: null,
      offendingHost: null,
      offendingLine: null,
    };
  }

  if (
    /could not resolve hostname/i.test(text) ||
    /nodename nor servname/i.test(text) ||
    /name or service not known/i.test(text)
  ) {
    return {
      kind: "dns_failed",
      fingerprint: null,
      offendingHost: null,
      offendingLine: null,
    };
  }

  return null;
}
