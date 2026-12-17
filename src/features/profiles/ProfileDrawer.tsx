import { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowLeft,
  ArrowRight,
  AtSign,
  ChevronDown,
  ChevronRight,
  FileDiff,
  Folder,
  FolderOpen,
  GitBranch,
  GitMerge,
  Globe,
  KeyRound,
  Loader2,
  Plus,
  Sparkles,
  Trash2,
  Users,
} from "lucide-react";
import { PlatformIcon } from "@/components/PlatformIcon";
import { TagInput } from "@/components/TagInput";
import {
  Badge,
  Button,
  Drawer,
  InfoTip,
  Input,
  Label,
  SegmentedControl,
  Select,
  Switch,
} from "@/components/ui";
import { api } from "@/lib/ipc";
import {
  PLATFORM_PRESETS,
  PROFILE_COLORS,
  cn,
  countMergeableEndpoints,
  countMergeableScopes,
  isSshHostPreferredKey,
  mergeCompatibleScopes,
  mergeDuplicateEndpoints,
  parseBackendError,
  pickDirectory,
  slugifyId,
  uid,
} from "@/lib/utils";
import { useAppStore, useI18n } from "@/stores/appStore";
import type {
  MatchScope,
  PlatformKind,
  Profile,
  Protocol,
  ScopeKind,
  SshEndpoint,
  SshKeyMeta,
} from "@/types/models";

type DrawerTab = "identity" | "ssh" | "scopes" | "advanced";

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

function makeBlankEndpoint(defaultKeyId = "", defaultKeyPath = ""): SshEndpoint {
  return {
    id: uid("ep"),
    keyId: defaultKeyId,
    keyPath: defaultKeyPath,
    platform: "github",
    hostname: "github.com",
    port: 22,
    user: "git",
    aliases: [],
    isDefaultHost: false,
    identitiesOnly: true,
    useKeychain: false,
    addKeysToAgent: false,
    proxyJump: null,
    proxyCommand: null,
    customKeySettingsUrl: null,
  };
}

function buildInitialDrawerState(
  initialProfile: Profile | null,
  prefill: ProfilePrefill | null,
  existingProfiles: Profile[],
  keys: SshKeyMeta[],
): {
  form: Profile;
  idTouched: boolean;
  expandedEndpoints: Record<string, boolean>;
  expandedScopes: Record<string, boolean>;
  manualKeyMode: Record<string, boolean>;
} {
  if (initialProfile) {
    const cloned = structuredClone(initialProfile);
    const manualKeyMode: Record<string, boolean> = {};
    for (const ep of cloned.endpoints) {
      if (
        ep.keyPath.trim() &&
        !keys.some(
          (k) => k.id === ep.keyId || k.displayPath === ep.keyPath || k.path === ep.keyPath,
        )
      ) {
        manualKeyMode[ep.id] = true;
      }
    }
    return {
      form: cloned,
      idTouched: true,
      expandedEndpoints:
        cloned.endpoints.length === 1 ? { [cloned.endpoints[0].id]: true } : {},
      expandedScopes: cloned.scopes.length === 1 ? { [cloned.scopes[0].id]: true } : {},
      manualKeyMode,
    };
  }

  const keyId = prefill?.keyId ?? "";
  const keyPath = prefill?.keyPath ?? "";
  const platform: PlatformKind = prefill?.platform ?? "github";
  const preset = PLATFORM_PRESETS[platform];
  const hostname = prefill?.hostname ?? preset.hostname;

  const ep = makeBlankEndpoint(keyId, keyPath);
  ep.platform = platform;
  ep.hostname = hostname;
  ep.port = preset.port;
  ep.user = preset.user;

  const hostTaken =
    Boolean(hostname) &&
    existingProfiles.some(
      (p) =>
        p.enabled &&
        p.endpoints.some(
          (e) => e.isDefaultHost && e.hostname.toLowerCase() === hostname.toLowerCase(),
        ),
    );
  ep.isDefaultHost = Boolean(hostname) && !hostTaken;

  const aliasSuffix = prefill?.accountTag
    ? prefill.accountTag
    : prefill?.scene
      ? prefill.numericSuffix
        ? `${prefill.scene}-${prefill.numericSuffix}`
        : prefill.scene
      : "";
  if (prefill && hostTaken && preset.aliasPrefix && aliasSuffix) {
    const claimed = new Set<string>();
    for (const p of existingProfiles) {
      for (const e of p.endpoints) {
        if (e.isDefaultHost) claimed.add(e.hostname.toLowerCase());
        for (const a of e.aliases) claimed.add(a.toLowerCase());
      }
    }
    const baseAlias = slugifyId(`${preset.aliasPrefix}-${aliasSuffix}`);
    let candidate = baseAlias;
    let n = 2;
    while (claimed.has(candidate.toLowerCase())) {
      candidate = `${baseAlias}-${n++}`;
    }
    ep.aliases = [candidate];
  }

  const prefillEmail = prefill?.email?.includes("@") ? prefill.email.trim() : "";
  let suggestedName = "";
  let suggestedId = "";
  let suggestedGitUser = "";
  if (prefill) {
    const platformLabel =
      platform !== "custom"
        ? preset.label
        : hostname === "codeup.aliyun.com"
          ? "Codeup"
          : "";
    const idPlatformPart =
      platform !== "custom"
        ? platform
        : hostname === "codeup.aliyun.com"
          ? "codeup"
          : "";

    if (prefill.accountTag) {
      suggestedName = platformLabel
        ? `${platformLabel} · ${prefill.accountTag}`
        : prefill.scene
          ? `${prefill.scene}-${prefill.accountTag}`
          : prefill.accountTag;
      const baseUser = prefill.accountTag.replace(/-\d+$/, "");
      if (baseUser && !/^\d+$/.test(baseUser)) {
        suggestedGitUser = baseUser;
      }
    } else if (prefill.scene) {
      const sceneLabel = prefill.numericSuffix
        ? `${prefill.scene}-${prefill.numericSuffix}`
        : prefill.scene;
      suggestedName = platformLabel ? `${platformLabel} · ${sceneLabel}` : sceneLabel;
    } else if (platformLabel) {
      suggestedName = prefill.numericSuffix
        ? `${platformLabel} ${prefill.numericSuffix}`
        : platformLabel;
    } else if (prefillEmail) {
      suggestedName = prefillEmail.split("@")[0] ?? "";
    }

    const rawIdParts = [
      prefill.scene,
      idPlatformPart,
      prefill.accountTag,
      !prefill.accountTag ? prefill.numericSuffix : undefined,
    ].filter(Boolean);
    const baseId =
      rawIdParts.length > 0
        ? slugifyId(rawIdParts.join("-"))
        : suggestedName
          ? slugifyId(suggestedName)
          : "";
    if (baseId) {
      const takenIds = new Set(existingProfiles.map((p) => p.id.toLowerCase()));
      let cid = baseId;
      let n = 2;
      while (takenIds.has(cid.toLowerCase())) {
        cid = `${baseId}-${n++}`;
      }
      suggestedId = cid;
    }
  }

  const defaultScopeKind: ScopeKind = platform === "custom" ? "all_host" : "owner_group";
  const initialScope = makeBlankScope(ep.id, defaultScopeKind);
  const color = PROFILE_COLORS[existingProfiles.length % PROFILE_COLORS.length];

  return {
    form: {
      id: suggestedId,
      name: suggestedName,
      color,
      gitUserName: suggestedGitUser,
      gitUserEmail: prefillEmail,
      routeStrategy: "ssh_alias",
      enabled: true,
      endpoints: [ep],
      scopes: [initialScope],
      signCommits: false,
      signingKeyPath: null,
      notes: null,
    },
    idTouched: Boolean(suggestedId),
    expandedEndpoints: { [ep.id]: true },
    expandedScopes: { [initialScope.id]: true },
    manualKeyMode: {},
  };
}

function makeBlankScope(endpointId: string | null, kind: ScopeKind = "owner_group"): MatchScope {
  return {
    id: uid("sc"),
    endpointId: kind === "gitdir" ? null : endpointId,
    kind,
    values: [],
    protocols:
      kind === "gitdir" ? [] : kind === "alias_only" ? ["ssh", "scp"] : ["ssh", "scp", "https"],
    caseInsensitiveVariants: kind === "owner_group" || kind === "single_repo",
    autoRewriteUrl: false,
    enabled: true,
  };
}

function isStandardPresetMatch(ep: SshEndpoint): boolean {
  if (ep.platform === "custom") return false;
  const preset = PLATFORM_PRESETS[ep.platform];
  return (
    ep.hostname.trim().toLowerCase() === preset.hostname.toLowerCase() &&
    (Number(ep.port) || 22) === preset.port &&
    (ep.user.trim() || "git") === preset.user
  );
}

function formatEndpointOptionLabel(ep: SshEndpoint, index: number, zh: boolean): string {
  const host = ep.hostname.trim()
    ? ep.port !== 22
      ? `${ep.hostname.trim()}:${ep.port}`
      : ep.hostname.trim()
    : zh
      ? "未填写"
      : "unnamed";
  const aliases = ep.aliases
    .map((a) => a.trim())
    .filter((a) => a && a.toLowerCase() !== ep.hostname.trim().toLowerCase());
  if (aliases.length > 0 && !ep.isDefaultHost) {
    return `#${index + 1} ${aliases[0]} → ${host}`;
  }
  if (ep.isDefaultHost && aliases.length > 0) {
    return `#${index + 1} ${host} (${aliases[0]})`;
  }
  return `#${index + 1} ${host}`;
}

function FieldLabel({
  label,
  tip,
  tipWidth,
  right,
}: {
  label: string;
  tip?: React.ReactNode;
  tipWidth?: number;
  right?: React.ReactNode;
}) {
  return (
    <div className="mb-1.5 flex items-center justify-between gap-2">
      <div className="flex items-center gap-1 min-w-0">
        <span className="text-[12px] font-medium text-foreground/85">{label}</span>
        {tip && <InfoTip content={tip} width={tipWidth} />}
      </div>
      {right && <div className="shrink-0">{right}</div>}
    </div>
  );
}

export function ProfileDrawer({
  open,
  initialProfile,
  prefill = null,
  onClose,
  onOpenNewKeyModal,
}: {
  open: boolean;
  initialProfile: Profile | null;
  prefill?: ProfilePrefill | null;
  onClose: () => void;
  onOpenNewKeyModal: (
    emailHint: string,
    onCreated: (keyId: string, displayPath: string) => void,
  ) => void;
}) {
  const { zh, t } = useI18n();
  const committedConfig = useAppStore((s) => s.committedConfig);
  const draftConfig = useAppStore((s) => s.draftConfig);
  const applying = useAppStore((s) => s.applying);
  const settings = useAppStore((s) => s.settings);
  const keys = useAppStore((s) => s.keys);
  const health = useAppStore((s) => s.health);
  const externalHosts = useAppStore((s) => s.externalHosts);
  const commitOrStage = useAppStore((s) => s.commitOrStage);
  const openDiffPreview = useAppStore((s) => s.openDiffPreview);
  const addToast = useAppStore((s) => s.addToast);

  const isMac = health?.os === "macos";
  const isEdit = Boolean(initialProfile);
  const isReadOnly = committedConfig.protectionMode === "read_only";
  const actionBlocked = isReadOnly || applying;
  const blockedTip = isReadOnly
    ? zh
      ? "当前处于只读模式，请先前往设置切换防串号模式"
      : "Read-only mode active; switch guard mode in Settings"
    : applying
      ? zh
        ? "正在应用配置，请稍候"
        : "Applying changes, please wait"
      : undefined;

  const [initialState] = useState(() =>
    buildInitialDrawerState(initialProfile, prefill, draftConfig.profiles, keys),
  );
  const [activeTab, setActiveTab] = useState<DrawerTab>("identity");
  const [form, setForm] = useState<Profile>(initialState.form);
  const [idTouched, setIdTouched] = useState(initialState.idTouched);
  const [expandedEndpoints, setExpandedEndpoints] = useState<Record<string, boolean>>(
    initialState.expandedEndpoints,
  );
  const [expandedHostFields, setExpandedHostFields] = useState<Record<string, boolean>>({});
  const [manualKeyMode, setManualKeyMode] = useState<Record<string, boolean>>(
    initialState.manualKeyMode,
  );
  const [showAllKeysByEp, setShowAllKeysByEp] = useState<Record<string, boolean>>({});
  const [expandedEpAdv, setExpandedEpAdv] = useState<Record<string, boolean>>({});
  const [expandedScopes, setExpandedScopes] = useState<Record<string, boolean>>(
    initialState.expandedScopes,
  );
  const [expandedScopeMore, setExpandedScopeMore] = useState<Record<string, boolean>>({});
  const [portDrafts, setPortDrafts] = useState<Record<string, string>>({});
  const [detectingScopeId, setDetectingScopeId] = useState<string | null>(null);
  const drawerSessionRef = useRef(0);
  const detectSeqRef = useRef(0);
  const syncedInputRef = useRef({ open, initialProfile, prefill });
  const formRef = useRef(form);
  formRef.current = form;

  const deduplicateProfileId = (raw: string): string => {
    const base = slugifyId(raw);
    const taken = new Set(draftConfig.profiles.map((p) => p.id.toLowerCase()));
    let candidate = base;
    let n = 2;
    while (taken.has(candidate.toLowerCase())) {
      candidate = `${base}-${n++}`;
    }
    return candidate;
  };

  useEffect(() => {
    drawerSessionRef.current++;
    detectSeqRef.current++;
    const prev = syncedInputRef.current;
    syncedInputRef.current = { open, initialProfile, prefill };
    if (
      prev.open === open &&
      prev.initialProfile === initialProfile &&
      prev.prefill === prefill
    ) {
      return () => {
        drawerSessionRef.current++;
        detectSeqRef.current++;
      };
    }
    if (!open) {
      setDetectingScopeId(null);
      return;
    }
    const next = buildInitialDrawerState(initialProfile, prefill, draftConfig.profiles, keys);
    setActiveTab("identity");
    setExpandedHostFields({});
    setExpandedEpAdv({});
    setExpandedScopeMore({});
    setPortDrafts({});
    setDetectingScopeId(null);
    setForm(next.form);
    setIdTouched(next.idTouched);
    setExpandedEndpoints(next.expandedEndpoints);
    setExpandedScopes(next.expandedScopes);
    setManualKeyMode(next.manualKeyMode);
    setShowAllKeysByEp({});
    return () => {
      drawerSessionRef.current++;
      detectSeqRef.current++;
    };
  }, [open, initialProfile, prefill]);

  const mergeableCount = useMemo(() => countMergeableEndpoints(form), [form]);
  const mergeableScopeCount = useMemo(() => countMergeableScopes(form), [form]);

  const checkHostConflict = (token: string, currentEpId: string): string | null => {
    const low = token.trim().toLowerCase();
    if (!low) return null;
    for (const p of draftConfig.profiles) {
      if (!p.enabled) continue;
      if (isEdit && initialProfile && p.id === initialProfile.id) continue;
      for (const e of p.endpoints) {
        const claims = [...(e.isDefaultHost ? [e.hostname] : []), ...e.aliases].map((s) =>
          s.toLowerCase(),
        );
        if (claims.includes(low)) {
          return zh ? `与「${p.name}」冲突` : `Collides with "${p.name}"`;
        }
      }
    }
    for (const e of form.endpoints) {
      if (e.id === currentEpId) continue;
      const claims = [...(e.isDefaultHost ? [e.hostname] : []), ...e.aliases].map((s) =>
        s.toLowerCase(),
      );
      if (claims.includes(low)) {
        return zh ? "与当前账号其他服务器重复" : "Duplicate in this profile";
      }
    }
    for (const eh of externalHosts) {
      if (eh.patterns.some((pt) => pt !== "*" && pt.toLowerCase() === low)) {
        return zh ? "与外部 SSH Host 重名" : "Collides with unmanaged SSH Host";
      }
    }
    return null;
  };

  const isHostnameClaimedByOther = (hostname: string, currentEpId: string): boolean => {
    const low = hostname.trim().toLowerCase();
    if (!low) return false;
    return Boolean(checkHostConflict(low, currentEpId));
  };

  const anySshConflict = useMemo(
    () =>
      form.endpoints.some(
        (ep) =>
          (ep.isDefaultHost && Boolean(checkHostConflict(ep.hostname, ep.id))) ||
          ep.aliases.some((a) => Boolean(checkHostConflict(a, ep.id))),
      ),
    [form.endpoints, draftConfig.profiles, externalHosts, isEdit, initialProfile],
  );

  const handleMergeDuplicateEndpoints = () => {
    const { profile: merged, mergedCount } = mergeDuplicateEndpoints(form);
    if (mergedCount === 0) return;
    setForm(merged);
    if (merged.endpoints.length === 1) {
      setExpandedEndpoints({ [merged.endpoints[0].id]: true });
    }
    addToast(
      "success",
      zh
        ? `已合并 ${mergedCount} 条同服务器端点（保存后生效）`
        : `Merged ${mergedCount} duplicate endpoint(s) (save to apply)`,
    );
  };

  const handleMergeCompatibleScopes = () => {
    const { profile: merged, mergedCount } = mergeCompatibleScopes(form);
    if (mergedCount === 0) return;
    setForm(merged);
    if (merged.scopes.length === 1) {
      setExpandedScopes({ [merged.scopes[0].id]: true });
    }
    addToast(
      "success",
      zh
        ? `已合并 ${mergedCount} 条同类匹配规则（保存后生效）`
        : `Merged ${mergedCount} compatible scope(s) (save to apply)`,
    );
  };

  const updateEndpoint = (epId: string, patch: Partial<SshEndpoint>) => {
    setForm((prev) => ({
      ...prev,
      endpoints: prev.endpoints.map((e) => (e.id === epId ? { ...e, ...patch } : e)),
    }));
  };

  const applyPlatformPreset = (epId: string, kind: PlatformKind) => {
    const preset = PLATFORM_PRESETS[kind];
    const claimed =
      kind !== "custom" &&
      Boolean(preset.hostname) &&
      isHostnameClaimedByOther(preset.hostname, epId);
    updateEndpoint(epId, {
      platform: kind,
      hostname: preset.hostname || "",
      port: preset.port,
      user: preset.user,
      ...(kind !== "custom" ? { isDefaultHost: !claimed } : {}),
    });
    setPortDrafts((prev) => {
      if (!(epId in prev)) return prev;
      const next = { ...prev };
      delete next[epId];
      return next;
    });
    setExpandedHostFields((prev) => ({ ...prev, [epId]: kind === "custom" }));
  };

  const updateScope = (scopeId: string, patch: Partial<MatchScope>) => {
    setForm((prev) => ({
      ...prev,
      scopes: prev.scopes.map((s) => (s.id === scopeId ? { ...s, ...patch } : s)),
    }));
  };

  const toggleProtocol = (scope: MatchScope, proto: Protocol) => {
    const exists = scope.protocols.includes(proto);
    const next = exists
      ? scope.protocols.filter((p) => p !== proto)
      : [...scope.protocols, proto];
    updateScope(scope.id, { protocols: next });
  };

  const handleDetectOwner = async (scope: MatchScope) => {
    const targetEp =
      (scope.endpointId ? form.endpoints.find((e) => e.id === scope.endpointId) : null) ??
      form.endpoints.find((e) => e.hostname.trim() && e.keyPath.trim()) ??
      form.endpoints[0];
    if (!targetEp || !targetEp.hostname.trim() || !targetEp.keyPath.trim()) {
      addToast(
        "warning",
        zh
          ? "请先在「SSH 连接」填写服务器地址并选择私钥"
          : "Please set a server hostname and select an SSH key in the SSH tab first",
      );
      return;
    }

    const session = drawerSessionRef.current;
    const seq = ++detectSeqRef.current;
    const scopeId = scope.id;
    setDetectingScopeId(scopeId);
    try {
      const res = await api.detectSshOwner({
        hostname: targetEp.hostname.trim(),
        port: Number(targetEp.port) || 22,
        user: targetEp.user.trim() || "git",
        keyPath: targetEp.keyPath.trim(),
        proxyJump: targetEp.proxyJump,
        proxyCommand: targetEp.proxyCommand,
      });
      if (session !== drawerSessionRef.current || seq !== detectSeqRef.current) return;

      if (res.success && res.authenticatedUser) {
        const owner = res.authenticatedUser.trim();
        const latestScope = formRef.current.scopes.find((s) => s.id === scopeId);
        if (!latestScope) return;
        const exactIdx = latestScope.values.findIndex((v) => v === owner);
        const ciIdx = latestScope.values.findIndex(
          (v) => v.toLowerCase() === owner.toLowerCase(),
        );
        if (exactIdx >= 0) {
          addToast(
            "info",
            zh ? `检测到账号「${owner}」（已在列表中）` : `Detected "${owner}" (already listed)`,
          );
        } else {
          setForm((prev) => ({
            ...prev,
            scopes: prev.scopes.map((s) => {
              if (s.id !== scopeId) return s;
              if (s.values.some((v) => v === owner)) return s;
              const idx = s.values.findIndex((v) => v.toLowerCase() === owner.toLowerCase());
              if (idx >= 0) {
                const nextVals = [...s.values];
                nextVals[idx] = owner;
                return { ...s, values: nextVals };
              }
              return { ...s, values: [...s.values, owner] };
            }),
          }));
          if (ciIdx >= 0) {
            addToast(
              "success",
              zh
                ? `已更新为平台精确大小写：${owner}`
                : `Updated casing to exact platform handle: ${owner}`,
            );
          } else {
            addToast(
              "success",
              zh
                ? `已自动填入账号「${owner}」（第三方组织/群组请手动补充）`
                : `Added detected account "${owner}" (add organizations manually if needed)`,
            );
          }
        }
      } else if (res.success) {
        addToast(
          "info",
          zh
            ? `SSH 已连通，但该平台未返回账号名，请手动填写（${res.summary}）`
            : `Connected, but server banner did not include a username (${res.summary})`,
        );
      } else if (res.summary.toLowerCase().includes("permission denied")) {
        addToast(
          "warning",
          zh
            ? "认证未通过：请确认已将 .pub 公钥上传到平台（若私钥有密码，需先加入 ssh-agent）"
            : "Permission denied: make sure the .pub key is uploaded to the platform",
        );
      } else {
        addToast(
          "error",
          zh ? `检测失败：${res.summary}` : `Detection failed: ${res.summary}`,
        );
      }
    } catch (err) {
      if (session === drawerSessionRef.current && seq === detectSeqRef.current) {
        addToast("error", parseBackendError(err).message);
      }
    } finally {
      if (session === drawerSessionRef.current && seq === detectSeqRef.current) {
        setDetectingScopeId(null);
      }
    }
  };

  const resolveClampedPort = (epId: string, fallbackPort: number): number => {
    const raw = portDrafts[epId];
    const source = raw !== undefined ? raw.trim() : String(fallbackPort);
    if (!source) return 22;
    const parsed = Math.floor(Number(source));
    if (!Number.isFinite(parsed)) return 22;
    if (parsed < 1) return raw !== undefined ? 1 : 22;
    return Math.min(65535, parsed);
  };

  const buildNextConfig = (): typeof draftConfig => {
    const resolvedId =
      isEdit || idTouched
        ? slugifyId(form.id || form.name || form.gitUserName)
        : form.id.trim()
          ? deduplicateProfileId(form.id)
          : deduplicateProfileId(form.name || form.gitUserName);
    const cleaned: Profile = {
      ...form,
      id: resolvedId,
      name: form.name.trim() || form.id.trim() || "Profile",
      gitUserName: form.gitUserName.trim(),
      gitUserEmail: form.gitUserEmail.trim(),
      endpoints: form.endpoints.map((e) => ({
        ...e,
        hostname: e.hostname.trim(),
        user: e.user.trim() || "git",
        port: resolveClampedPort(e.id, e.port),
        aliases: e.aliases.map((a) => a.trim()).filter(Boolean),
        keyPath: e.keyPath.trim(),
      })),
    };
    const next = structuredClone(draftConfig);
    if (isEdit && initialProfile) {
      const idx = next.profiles.findIndex((p) => p.id === initialProfile.id);
      if (idx >= 0) {
        next.profiles[idx] = cleaned;
      } else {
        next.profiles.push(cleaned);
      }
      if (cleaned.id !== initialProfile.id) {
        const oldPrefix = `${initialProfile.id}::`;
        const newPrefix = `${cleaned.id}::`;
        if (next.defaultProfileId === initialProfile.id) {
          next.defaultProfileId = cleaned.id;
        }
        next.customRules = next.customRules.map((r) =>
          r.profileId === initialProfile.id ? { ...r, profileId: cleaned.id } : r,
        );
        next.disabledRuleConditions = next.disabledRuleConditions.map((c) =>
          c.startsWith(oldPrefix) ? `${newPrefix}${c.slice(oldPrefix.length)}` : c,
        );
        next.ruleOrder = next.ruleOrder.map((k) =>
          k.startsWith(oldPrefix) ? `${newPrefix}${k.slice(oldPrefix.length)}` : k,
        );
      }
    } else {
      next.profiles.push(cleaned);
    }
    return next;
  };

  const identityReady =
    Boolean(form.name.trim()) &&
    Boolean(form.gitUserName.trim()) &&
    form.gitUserEmail.includes("@");
  const canSubmit = identityReady;

  const handleSave = async () => {
    if (actionBlocked || !canSubmit) return;
    const next = buildNextConfig();
    const ok = await commitOrStage({
      nextConfig: next,
      reason: `${isEdit ? t.profiles.saveReason : t.profiles.createReason}: ${form.name.trim()}`,
    });
    if (ok) onClose();
  };

  const handlePreview = async () => {
    if (actionBlocked || !canSubmit) return;
    const session = drawerSessionRef.current;
    const next = buildNextConfig();
    await openDiffPreview({
      config: next,
      reason: `${isEdit ? t.profiles.saveReason : t.profiles.createReason}: ${form.name.trim()}`,
      onApplied: () => {
        if (session === drawerSessionRef.current) onClose();
      },
    });
  };

  const renderEndpointEditor = (ep: SshEndpoint) => {
    const hostConflict = ep.isDefaultHost ? checkHostConflict(ep.hostname, ep.id) : null;
    const aliasConflicts = ep.aliases
      .map((a) => ({ alias: a, msg: checkHostConflict(a, ep.id) }))
      .filter((x) => x.msg);
    const showHostInputs =
      ep.platform === "custom" || Boolean(expandedHostFields[ep.id]) || !isStandardPresetMatch(ep);
    const isManualKey = Boolean(manualKeyMode[ep.id]);
    const matchedKey = keys.find(
      (k) => k.id === ep.keyId || k.displayPath === ep.keyPath || k.path === ep.keyPath,
    );
    const advOpen = Boolean(expandedEpAdv[ep.id]);
    const hostTakenByOther =
      !ep.isDefaultHost &&
      Boolean(ep.hostname.trim()) &&
      isHostnameClaimedByOther(ep.hostname, ep.id);

    return (
      <div className="space-y-4">
        {/* Platform selector */}
        <div className="space-y-2">
          <FieldLabel label={t.profiles.platform} />
          <div className="flex flex-wrap gap-1.5">
            {(Object.keys(PLATFORM_PRESETS) as PlatformKind[]).map((pk) => {
              const active = ep.platform === pk;
              return (
                <button
                  key={pk}
                  type="button"
                  onClick={() => applyPlatformPreset(ep.id, pk)}
                  className={cn(
                    "inline-flex items-center gap-1.5 rounded-[7px] border px-2.5 py-1.5 text-[12px] font-medium transition-all cursor-pointer",
                    active
                      ? "border-primary bg-primary text-primary-foreground shadow-xs"
                      : "border-border bg-card text-muted-foreground hover:text-foreground hover:border-input",
                  )}
                >
                  <PlatformIcon platform={pk} className="h-3.5 w-3.5" />
                  <span>
                    {pk === "custom" && zh ? "自建服务器" : PLATFORM_PRESETS[pk].label}
                  </span>
                </button>
              );
            })}
          </div>

          {!showHostInputs ? (
            <div className="flex items-center gap-2 text-[11px] text-muted-foreground">
              <span className="font-mono">
                {ep.user || "git"}@{ep.hostname}:{ep.port || 22}
              </span>
              <button
                type="button"
                onClick={() => setExpandedHostFields((prev) => ({ ...prev, [ep.id]: true }))}
                className="text-muted-foreground/80 underline underline-offset-2 hover:text-foreground cursor-pointer"
              >
                {zh ? "自定义主机/端口" : "Customize"}
              </button>
            </div>
          ) : (
            <div className="grid gap-2.5 pt-1 sm:grid-cols-12">
              <div className="sm:col-span-6">
                <Label>{t.profiles.hostname}</Label>
                <Input
                  className="font-mono"
                  value={ep.hostname}
                  placeholder="git.company.com / 10.x.x.x"
                  onChange={(e) => updateEndpoint(ep.id, { hostname: e.target.value })}
                />
              </div>
              <div className="sm:col-span-3">
                <Label>{t.profiles.port}</Label>
                <Input
                  className="font-mono"
                  type="number"
                  min={1}
                  max={65535}
                  value={portDrafts[ep.id] ?? String(ep.port)}
                  onChange={(e) => {
                    const raw = e.target.value;
                    setPortDrafts((prev) => ({ ...prev, [ep.id]: raw }));
                    if (raw.trim() !== "") {
                      const n = Math.floor(Number(raw));
                      if (Number.isFinite(n) && n >= 1 && n <= 65535) {
                        updateEndpoint(ep.id, { port: n });
                      }
                    }
                  }}
                  onBlur={() => {
                    if (portDrafts[ep.id] === undefined) return;
                    const clamped = resolveClampedPort(ep.id, ep.port);
                    updateEndpoint(ep.id, { port: clamped });
                    setPortDrafts((prev) => {
                      const next = { ...prev };
                      delete next[ep.id];
                      return next;
                    });
                  }}
                />
              </div>
              <div className="sm:col-span-3">
                <Label>{t.profiles.sshUser}</Label>
                <Input
                  className="font-mono"
                  value={ep.user}
                  placeholder="git"
                  onChange={(e) => updateEndpoint(ep.id, { user: e.target.value })}
                />
              </div>
            </div>
          )}
        </div>

        {/* Single unified SSH Private Key control */}
        <div>
          <FieldLabel
            label={t.profiles.sshKey}
            right={
              <div className="flex items-center gap-2.5">
                <button
                  type="button"
                  onClick={() =>
                    setManualKeyMode((prev) => ({ ...prev, [ep.id]: !prev[ep.id] }))
                  }
                  className="text-[11px] text-muted-foreground hover:text-foreground underline underline-offset-2 cursor-pointer"
                >
                  {isManualKey
                    ? zh
                      ? "从列表选择"
                      : "Pick from list"
                    : zh
                      ? "手填路径"
                      : "Custom path"}
                </button>
                <Button
                  variant="subtle"
                  size="xs"
                  disabled={actionBlocked}
                  title={blockedTip}
                  onClick={() => {
                    const session = drawerSessionRef.current;
                    const epId = ep.id;
                    onOpenNewKeyModal(form.gitUserEmail, (keyId, displayPath) => {
                      if (session !== drawerSessionRef.current) return;
                      updateEndpoint(epId, { keyId, keyPath: displayPath });
                      setManualKeyMode((prev) => ({ ...prev, [epId]: false }));
                    });
                  }}
                >
                  <KeyRound className="h-3 w-3" />
                  {t.profiles.quickNewKey}
                </Button>
              </div>
            }
          />
          {isManualKey ? (
            <Input
              className="font-mono text-[12px]"
              value={ep.keyPath}
              placeholder="~/.ssh/id_ed25519_..."
              onChange={(e) => {
                const val = e.target.value;
                const fileName = val.split(/[\\/]/).pop() ?? "";
                updateEndpoint(ep.id, { keyPath: val, keyId: fileName });
              }}
            />
          ) : (
            (() => {
              const showAllForEp = Boolean(showAllKeysByEp[ep.id]);
              let hiddenHostKeyCount = 0;
              const selectableKeys = keys.filter((k) => {
                if (showAllForEp || matchedKey?.id === k.id) return true;
                if (isSshHostPreferredKey(k)) {
                  hiddenHostKeyCount++;
                  return false;
                }
                return true;
              });
              return (
                <>
                  <Select
                    className="font-mono text-[12px]"
                    value={matchedKey ? matchedKey.id : ""}
                    onChange={(e) => {
                      if (!e.target.value) {
                        updateEndpoint(ep.id, { keyId: "", keyPath: "" });
                        return;
                      }
                      const found = keys.find((k) => k.id === e.target.value);
                      if (found) {
                        updateEndpoint(ep.id, { keyId: found.id, keyPath: found.displayPath });
                      }
                    }}
                  >
                    <option value="">{t.profiles.selectKey}</option>
                    {selectableKeys.map((k) => {
                      const isHostKey = isSshHostPreferredKey(k);
                      const tag =
                        k.referencedBy.length > 0
                          ? zh
                            ? "（已绑定）"
                            : " (in use)"
                          : isHostKey
                            ? zh
                              ? "（SSH 主机）"
                              : " (SSH host)"
                            : "";
                      return (
                        <option key={k.id} value={k.id}>
                          {k.filename}
                          {tag}
                        </option>
                      );
                    })}
                  </Select>
                  {(hiddenHostKeyCount > 0 || showAllForEp) && (
                    <label className="mt-1.5 inline-flex items-center gap-1.5 text-[11px] text-muted-foreground cursor-pointer select-none">
                      <input
                        type="checkbox"
                        className="h-3.5 w-3.5 rounded border-border accent-primary cursor-pointer"
                        checked={showAllForEp}
                        onChange={(e) =>
                          setShowAllKeysByEp((prev) => ({
                            ...prev,
                            [ep.id]: e.target.checked,
                          }))
                        }
                      />
                      <span>
                        {showAllForEp
                          ? zh
                            ? "隐藏 SSH 主机密钥"
                            : "Hide SSH host keys"
                          : zh
                            ? `显示全部密钥（含 ${hiddenHostKeyCount} 把 SSH 主机密钥）`
                            : `Show all keys (+${hiddenHostKeyCount} SSH host)`}
                      </span>
                    </label>
                  )}
                </>
              );
            })()
          )}
        </div>

        {/* SSH Aliases */}
        <div>
          <FieldLabel
            label={t.profiles.aliases}
            tip={t.profiles.aliasesTip}
            right={
              ep.isDefaultHost ? (
                <span className="text-[11px] text-muted-foreground/70">
                  {zh ? "选填" : "Optional"}
                </span>
              ) : undefined
            }
          />
          <TagInput
            values={ep.aliases}
            maxVisible={6}
            onChange={(aliases) => updateEndpoint(ep.id, { aliases })}
            placeholder={t.profiles.aliasesPh}
          />
          {hostTakenByOther && ep.aliases.length === 0 && (
            <p className="mt-1.5 text-[11px] text-amber-700 dark:text-amber-400">
              {zh
                ? `${ep.hostname} 的默认账号已被其他账号占用，建议添加一个别名（如 ${PLATFORM_PRESETS[ep.platform].aliasPrefix || "git"}-work）。`
                : `${ep.hostname} is already claimed by another profile — add an SSH alias to avoid collision.`}
            </p>
          )}
          {aliasConflicts.length > 0 && (
            <div className="mt-1.5 flex flex-wrap gap-1.5">
              {aliasConflicts.map((c) => (
                <Badge key={c.alias} variant="destructive">
                  {c.alias}: {c.msg}
                </Badge>
              ))}
            </div>
          )}
        </div>

        {/* Default direct host */}
        <div className="flex items-center justify-between gap-3 rounded-[8px] border border-border/80 bg-muted/25 px-3 py-2.5">
          <div className="flex flex-wrap items-center gap-1.5 min-w-0">
            <span className="text-[12px] text-foreground/90 break-all">
              {ep.hostname.trim()
                ? zh
                  ? `设为 ${ep.hostname.trim()} 默认账号`
                  : `Default account for ${ep.hostname.trim()}`
                : t.profiles.defaultHostToggle}
            </span>
            <InfoTip content={t.profiles.defaultHostHelp} />
            {hostConflict && <Badge variant="destructive">{hostConflict}</Badge>}
          </div>
          <Switch
            checked={ep.isDefaultHost}
            aria-label={
              ep.hostname.trim()
                ? zh
                  ? `设为 ${ep.hostname.trim()} 默认账号`
                  : `Default account for ${ep.hostname.trim()}`
                : t.profiles.defaultHostToggle
            }
            onCheckedChange={(v) => updateEndpoint(ep.id, { isDefaultHost: v })}
          />
        </div>

        {/* Collapsible connection details */}
        <div>
          <button
            type="button"
            onClick={() => setExpandedEpAdv((prev) => ({ ...prev, [ep.id]: !prev[ep.id] }))}
            className="flex items-center gap-1 text-[11.5px] font-medium text-muted-foreground hover:text-foreground cursor-pointer"
          >
            {advOpen ? (
              <ChevronDown className="h-3.5 w-3.5" />
            ) : (
              <ChevronRight className="h-3.5 w-3.5" />
            )}
            {t.profiles.advancedOpts}
          </button>
          {advOpen && (
            <div className="mt-2.5 space-y-3 rounded-[8px] border border-border/80 bg-muted/20 p-3">
              <div className="flex items-center justify-between gap-3">
                <div className="flex items-center gap-1">
                  <span className="text-[11.5px] text-foreground/85">
                    {t.profiles.identitiesOnly}
                  </span>
                  <InfoTip content={t.profiles.identitiesOnlyTip} />
                </div>
                <Switch
                  checked={ep.identitiesOnly}
                  aria-label={t.profiles.identitiesOnly}
                  onCheckedChange={(v) => updateEndpoint(ep.id, { identitiesOnly: v })}
                />
              </div>
              <div className="flex items-center justify-between gap-3">
                <span className="text-[11.5px] text-muted-foreground">
                  {t.profiles.addKeysToAgent}
                </span>
                <Switch
                  checked={ep.addKeysToAgent}
                  aria-label={t.profiles.addKeysToAgent}
                  onCheckedChange={(v) => updateEndpoint(ep.id, { addKeysToAgent: v })}
                />
              </div>
              {isMac && (
                <div className="flex items-center justify-between gap-3">
                  <span className="text-[11.5px] text-muted-foreground">
                    {t.profiles.useKeychain}
                  </span>
                  <Switch
                    checked={ep.useKeychain}
                    aria-label={t.profiles.useKeychain}
                    onCheckedChange={(v) => updateEndpoint(ep.id, { useKeychain: v })}
                  />
                </div>
              )}
              <div className="grid gap-2.5 pt-0.5 sm:grid-cols-2">
                <div>
                  <Label>{t.profiles.proxyJump}</Label>
                  <Input
                    className="font-mono text-[11.5px]"
                    value={ep.proxyJump ?? ""}
                    placeholder="bastion"
                    onChange={(e) =>
                      updateEndpoint(ep.id, { proxyJump: e.target.value || null })
                    }
                  />
                </div>
                <div>
                  <Label>{t.profiles.proxyCommand}</Label>
                  <Input
                    className="font-mono text-[11.5px]"
                    value={ep.proxyCommand ?? ""}
                    placeholder="nc -X 5 -x 127.0.0.1:7890 %h %p"
                    onChange={(e) =>
                      updateEndpoint(ep.id, { proxyCommand: e.target.value || null })
                    }
                  />
                </div>
              </div>
            </div>
          )}
        </div>
      </div>
    );
  };

  const renderScopeEditor = (sc: MatchScope, isSingle: boolean) => {
    const moreOpen = Boolean(expandedScopeMore[sc.id]);
    const eps = sc.endpointId
      ? form.endpoints.filter((e) => e.id === sc.endpointId)
      : form.endpoints;
    const hasAlias = eps.some((e) =>
      e.aliases.some(
        (a) =>
          a.trim().length > 0 && a.trim().toLowerCase() !== e.hostname.trim().toLowerCase(),
      ),
    );
    const availableProtos: Array<{ id: Protocol; label: string }> = [
      { id: "ssh", label: "ssh://" },
      { id: "scp", label: "git@:" },
      ...(sc.kind === "alias_only" ? [] : [{ id: "https" as const, label: "https://" }]),
    ];
    const protoSummary = availableProtos
      .filter((p) => sc.protocols.includes(p.id))
      .map((p) => p.label)
      .join(" · ");

    return (
      <div className="space-y-3.5">
        <div className="flex flex-wrap items-end gap-2">
          <div className="flex-1 min-w-[180px]">
            <FieldLabel
              label={t.profiles.scopeKind}
              right={
                isSingle ? (
                  <div className="flex items-center gap-1.5">
                    <Switch
                      checked={sc.enabled}
                      aria-label={sc.enabled ? t.common.disable : t.common.enable}
                      onCheckedChange={(v) => updateScope(sc.id, { enabled: v })}
                    />
                    <button
                      type="button"
                      aria-label={zh ? "删除匹配规则" : "Remove match scope"}
                      title={t.common.delete}
                      onClick={() =>
                        setForm((prev) => ({
                          ...prev,
                          scopes: prev.scopes.filter((x) => x.id !== sc.id),
                        }))
                      }
                      className="rounded p-1 text-muted-foreground hover:bg-accent hover:text-destructive cursor-pointer transition-colors"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                ) : undefined
              }
            />
            <Select
              value={sc.kind}
              onChange={(e) => {
                const nextKind = e.target.value as ScopeKind;
                updateScope(sc.id, {
                  kind: nextKind,
                  endpointId:
                    nextKind === "gitdir" ? null : sc.endpointId ?? form.endpoints[0]?.id ?? null,
                  protocols:
                    nextKind === "gitdir"
                      ? []
                      : nextKind === "alias_only"
                        ? ["ssh", "scp"]
                        : sc.protocols.length > 0
                          ? sc.protocols
                          : ["ssh", "scp", "https"],
                });
              }}
            >
              <option value="owner_group">{t.profiles.kindOwnerGroup}</option>
              <option value="all_host">{t.profiles.kindAllHost}</option>
              <option value="gitdir">{t.profiles.kindGitdir}</option>
              <option value="single_repo">{t.profiles.kindSingleRepo}</option>
              <option value="alias_only">{t.profiles.kindAliasOnly}</option>
            </Select>
          </div>

          {sc.kind !== "gitdir" && form.endpoints.length > 1 && (
            <div className="w-[175px]">
              <FieldLabel label={t.profiles.scopeEndpoint} />
              <Select
                value={sc.endpointId ?? ""}
                onChange={(e) => updateScope(sc.id, { endpointId: e.target.value || null })}
              >
                <option value="">{t.profiles.allEndpoints}</option>
                {form.endpoints.map((ep, i) => (
                  <option key={ep.id} value={ep.id}>
                    {formatEndpointOptionLabel(ep, i, zh)}
                  </option>
                ))}
              </Select>
            </div>
          )}
        </div>

        {(sc.kind === "all_host" || sc.kind === "alias_only") && (
          <p className="text-[11.5px] leading-relaxed text-muted-foreground">
            {sc.kind === "all_host" ? t.profiles.allHostHint : t.profiles.aliasOnlyHint}
          </p>
        )}

        {(sc.kind === "owner_group" ||
          sc.kind === "single_repo" ||
          sc.kind === "gitdir") && (
          <div>
            <FieldLabel
              label={
                sc.kind === "owner_group"
                  ? zh
                    ? "账号 / 组织名"
                    : "Owners / Orgs"
                  : sc.kind === "single_repo"
                    ? zh
                      ? "仓库路径"
                      : "Repositories"
                    : zh
                      ? "本地文件夹"
                      : "Local Folders"
              }
              tipWidth={sc.kind === "owner_group" ? 296 : 256}
              tip={
                sc.kind === "owner_group" ? (
                  zh ? (
                    <div className="space-y-1.5">
                      <p className="font-medium">
                        不是 Git 提交署名，填仓库链接里域名后面那一段：
                      </p>
                      <div className="space-y-1 text-[10.5px] opacity-90">
                        <div>
                          <span className="font-medium">• 个人号：</span>
                          <span className="font-mono">
                            github.com:<span className="underline">alice</span>/demo.git
                          </span>{" "}
                          → 填 <span className="font-mono font-semibold">alice</span>
                          （上传公钥后可点右侧「自动检测」）
                        </div>
                        <div>
                          <span className="font-medium">• 组织/团队：</span>
                          <span className="font-mono">
                            github.com/<span className="underline">acme-org</span>/web
                          </span>{" "}
                          → 填 <span className="font-mono font-semibold">acme-org</span>
                          （在组织主页 URL 可见）
                        </div>
                        <div>
                          <span className="font-medium">• GitLab 分组：</span>
                          <span className="font-mono">
                            gitlab.com/<span className="underline">team/sub</span>/app
                          </span>{" "}
                          → 填 <span className="font-mono font-semibold">team</span> 或{" "}
                          <span className="font-mono font-semibold">team/sub</span>
                        </div>
                      </div>
                      <p className="text-[10px] opacity-75">
                        支持回车或英文逗号一次添加多个。
                      </p>
                    </div>
                  ) : (
                    <div className="space-y-1.5">
                      <p className="font-medium">
                        Not your Git commit name — enter the segment right after the host in your repo URL:
                      </p>
                      <div className="space-y-1 text-[10.5px] opacity-90">
                        <div>
                          • Personal: <span className="font-mono">github.com:alice/demo</span> →{" "}
                          <span className="font-mono font-semibold">alice</span> (or click Detect)
                        </div>
                        <div>
                          • Organization: <span className="font-mono">github.com/acme-org/web</span> →{" "}
                          <span className="font-mono font-semibold">acme-org</span>
                        </div>
                        <div>
                          • GitLab group: <span className="font-mono">gitlab.com/team/sub/app</span> →{" "}
                          <span className="font-mono font-semibold">team/sub</span>
                        </div>
                      </div>
                    </div>
                  )
                ) : sc.kind === "single_repo" ? (
                  zh
                    ? "填仓库链接里的「归属/仓库名」（无需 .git），例如 github.com:alice/demo.git → 填 alice/demo。"
                    : "Enter owner/repo without .git (e.g. alice/demo from github.com:alice/demo.git)."
                ) : zh
                  ? "该目录及所有子目录内的 Git 项目都会自动使用此账号（支持 ~/ 开头，可点右侧图标选择）。"
                  : "Matches every Git repository inside the folder and its subfolders (supports ~/)."
              }
            />
            <TagInput
              values={sc.values}
              maxVisible={6}
              onChange={(values) => updateScope(sc.id, { values })}
              placeholder={
                sc.kind === "owner_group"
                  ? t.profiles.scopeValuesOwnerPh
                  : sc.kind === "single_repo"
                    ? t.profiles.scopeValuesRepoPh
                    : t.profiles.scopeValuesDirPh
              }
              action={
                sc.kind === "gitdir" ? (
                  <Button
                    variant="outline"
                    size="default"
                    aria-label={t.profiles.pickDir}
                    title={t.profiles.pickDir}
                    onClick={async () => {
                      const session = drawerSessionRef.current;
                      const scopeId = sc.id;
                      try {
                        const picked = await pickDirectory(t.profiles.pickDir);
                        if (!picked || session !== drawerSessionRef.current) return;
                        const clean = picked.replace(/\\/g, "/");
                        const norm = clean.endsWith("/") ? clean : `${clean}/`;
                        setForm((prev) => ({
                          ...prev,
                          scopes: prev.scopes.map((s) => {
                            if (s.id !== scopeId) return s;
                            if (s.values.some((v) => v.toLowerCase() === norm.toLowerCase())) {
                              return s;
                            }
                            return { ...s, values: [...s.values, norm] };
                          }),
                        }));
                      } catch (err) {
                        if (session === drawerSessionRef.current) {
                          addToast("error", parseBackendError(err).message);
                        }
                      }
                    }}
                  >
                    <FolderOpen className="h-3.5 w-3.5" />
                  </Button>
                ) : sc.kind === "owner_group" ? (
                  <Button
                    variant="outline"
                    size="default"
                    disabled={detectingScopeId === sc.id}
                    title={
                      zh
                        ? "通过 ssh -T 联网握手自动识别此私钥在平台上的账号名（需已上传公钥）"
                        : "Detect platform username via ssh -T using the selected key (must be uploaded first)"
                    }
                    onClick={() => void handleDetectOwner(sc)}
                  >
                    {detectingScopeId === sc.id ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <Sparkles className="h-3.5 w-3.5" />
                    )}
                    <span className="text-[11.5px]">
                      {detectingScopeId === sc.id
                        ? zh
                          ? "检测中"
                          : "Checking"
                        : zh
                          ? "自动检测"
                          : "Detect"}
                    </span>
                  </Button>
                ) : undefined
              }
            />
          </div>
        )}

        {/* Primary multi-account convenience switch */}
        {(sc.kind === "owner_group" || sc.kind === "single_repo") && (
          <div className="flex items-center justify-between gap-3 rounded-[8px] border border-border/80 bg-muted/25 px-3 py-2.5">
            <div className="flex flex-wrap items-center gap-1.5 min-w-0">
              <span
                className={cn(
                  "text-[12px]",
                  hasAlias ? "text-foreground/90" : "text-muted-foreground/60",
                )}
              >
                {t.profiles.autoRewriteUrl}
              </span>
              <InfoTip content={t.profiles.autoRewriteUrlTip} />
              {!hasAlias && (
                <span className="text-[11px] text-muted-foreground/70">
                  ({t.profiles.autoRewriteNeedAlias})
                </span>
              )}
            </div>
            <Switch
              disabled={!hasAlias && !sc.autoRewriteUrl}
              checked={Boolean(sc.autoRewriteUrl)}
              aria-label={t.profiles.autoRewriteUrl}
              onCheckedChange={(v) => updateScope(sc.id, { autoRewriteUrl: v })}
            />
          </div>
        )}

        {/* Low-frequency protocol & case toggles folded quietly */}
        {sc.kind !== "gitdir" && (
          <div>
            <button
              type="button"
              onClick={() =>
                setExpandedScopeMore((prev) => ({ ...prev, [sc.id]: !prev[sc.id] }))
              }
              className="flex w-full items-center justify-between gap-2 text-[11.5px] text-muted-foreground hover:text-foreground cursor-pointer"
            >
              <span className="inline-flex items-center gap-1 font-medium">
                {moreOpen ? (
                  <ChevronDown className="h-3.5 w-3.5" />
                ) : (
                  <ChevronRight className="h-3.5 w-3.5" />
                )}
                {zh ? "更多匹配选项" : "More options"}
              </span>
              <span className="truncate font-mono text-[10.5px] text-muted-foreground/75">
                {protoSummary || (zh ? "未选协议" : "none")}
                {(sc.kind === "owner_group" || sc.kind === "single_repo") &&
                sc.caseInsensitiveVariants
                  ? zh
                    ? " · 兼容大小写"
                    : " · case-fold"
                  : ""}
              </span>
            </button>

            {moreOpen && (
              <div className="mt-2.5 space-y-2.5 rounded-[8px] border border-border/80 bg-muted/20 p-3">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="text-[11.5px] text-muted-foreground">
                    {t.profiles.protocols}
                  </span>
                  <div className="flex items-center gap-1.5">
                    {availableProtos.map((pr) => {
                      const active = sc.protocols.includes(pr.id);
                      return (
                        <button
                          key={pr.id}
                          type="button"
                          onClick={() => toggleProtocol(sc, pr.id)}
                          className={cn(
                            "rounded-[5px] border px-2 py-0.5 font-mono text-[11px] cursor-pointer transition-colors",
                            active
                              ? "border-foreground/30 bg-foreground/[0.08] font-medium text-foreground"
                              : "border-border bg-card text-muted-foreground/70 hover:text-foreground",
                          )}
                        >
                          {pr.label}
                        </button>
                      );
                    })}
                  </div>
                </div>

                {(sc.kind === "owner_group" || sc.kind === "single_repo") && (
                  <div className="flex items-center justify-between gap-3 border-t border-border/60 pt-2.5">
                    <div className="flex items-center gap-1">
                      <span className="text-[11.5px] text-muted-foreground">
                        {t.profiles.caseInsensitive}
                      </span>
                      <InfoTip content={t.profiles.caseInsensitiveTip} />
                    </div>
                    <Switch
                      checked={sc.caseInsensitiveVariants}
                      aria-label={t.profiles.caseInsensitive}
                      onCheckedChange={(v) =>
                        updateScope(sc.id, { caseInsensitiveVariants: v })
                      }
                    />
                  </div>
                )}
              </div>
            )}
          </div>
        )}
      </div>
    );
  };

  const tabOptions: Array<{ value: DrawerTab; label: string; badge?: number | string }> = [
    {
      value: "identity",
      label: zh ? (isEdit ? "基本身份" : "1. 身份") : isEdit ? "Identity" : "1. Identity",
    },
    {
      value: "ssh",
      label: zh ? (isEdit ? "SSH 连接" : "2. SSH") : isEdit ? "SSH" : "2. SSH",
      badge: anySshConflict ? "!" : form.endpoints.length > 1 ? form.endpoints.length : undefined,
    },
    {
      value: "scopes",
      label: zh ? (isEdit ? "匹配仓库" : "3. 仓库") : isEdit ? "Repos" : "3. Repos",
      badge: form.scopes.length > 1 ? form.scopes.length : undefined,
    },
    {
      value: "advanced",
      label: zh ? "高级" : "Advanced",
    },
  ];

  const renderFooter = () => {
    if (isEdit || activeTab === "scopes" || activeTab === "advanced") {
      return (
        <>
          <div className="flex items-center gap-1.5">
            {!isEdit && (
              <Button
                variant="ghost"
                size="sm"
                onClick={() => setActiveTab(activeTab === "advanced" ? "scopes" : "ssh")}
              >
                <ArrowLeft className="h-3.5 w-3.5" />
                {zh ? "上一步" : "Back"}
              </Button>
            )}
            <Button
              variant="outline"
              size="sm"
              disabled={!canSubmit || actionBlocked}
              title={blockedTip}
              onClick={() => void handlePreview()}
            >
              <FileDiff className="h-3.5 w-3.5" />
              {t.common.previewDiff}
            </Button>
          </div>
          <div className="flex items-center gap-2">
            {!identityReady ? (
              <button
                type="button"
                onClick={() => setActiveTab("identity")}
                className="text-[11px] text-amber-700 dark:text-amber-400 underline underline-offset-2 cursor-pointer"
              >
                {zh ? "请先补全身份" : "Complete identity"}
              </button>
            ) : (
              <Button variant="ghost" size="sm" onClick={onClose}>
                {t.common.cancel}
              </Button>
            )}
            <Button
              size="sm"
              disabled={!canSubmit || actionBlocked}
              title={blockedTip}
              onClick={() => void handleSave()}
            >
              {settings.writeMode === "draft" ? t.common.saveDraft : t.common.saveAndApply}
            </Button>
          </div>
        </>
      );
    }

    // Create mode step 1 & 2
    return (
      <>
        {activeTab === "ssh" ? (
          <Button variant="ghost" size="sm" onClick={() => setActiveTab("identity")}>
            <ArrowLeft className="h-3.5 w-3.5" />
            {zh ? "上一步" : "Back"}
          </Button>
        ) : (
          <Button variant="ghost" size="sm" onClick={onClose}>
            {t.common.cancel}
          </Button>
        )}
        <div className="flex items-center gap-2">
          {canSubmit && (
            <Button
              variant="outline"
              size="sm"
              disabled={actionBlocked}
              title={blockedTip}
              onClick={() => void handleSave()}
            >
              {zh ? "直接保存" : "Save now"}
            </Button>
          )}
          <Button
            size="sm"
            onClick={() => setActiveTab(activeTab === "identity" ? "ssh" : "scopes")}
          >
            {activeTab === "identity"
              ? zh
                ? "下一步：SSH"
                : "Next: SSH"
              : zh
                ? "下一步：匹配仓库"
                : "Next: Repos"}
            <ArrowRight className="h-3.5 w-3.5" />
          </Button>
        </div>
      </>
    );
  };

  return (
    <Drawer
      open={open}
      onClose={onClose}
      title={isEdit ? t.profiles.drawerEdit : t.profiles.drawerCreate}
      subtitle={`~/.gitconfig.d/${slugifyId(form.id || form.name || "profile")}`}
      widthClass="max-w-[500px]"
      footer={renderFooter()}
    >
      <div className="space-y-5">
        <SegmentedControl<DrawerTab>
          fullWidth
          value={activeTab}
          onChange={setActiveTab}
          options={tabOptions}
        />

        {/* Tab 1: Basic Identity */}
        {activeTab === "identity" && (
          <div className="space-y-4">
            <div>
              <FieldLabel label={t.profiles.displayName} tip={t.profiles.displayNameTip} />
              <Input
                value={form.name}
                placeholder={t.profiles.displayNamePh}
                onChange={(e) => {
                  const v = e.target.value;
                  setForm((prev) => ({
                    ...prev,
                    name: v,
                    id: idTouched || isEdit ? prev.id : v.trim() ? deduplicateProfileId(v) : "",
                  }));
                }}
              />
            </div>

            <div>
              <FieldLabel label={t.profiles.gitUserName} tip={t.profiles.gitUserNameTip} />
              <Input
                value={form.gitUserName}
                placeholder="Alice"
                onChange={(e) => setForm((prev) => ({ ...prev, gitUserName: e.target.value }))}
              />
            </div>

            <div>
              <FieldLabel label={t.profiles.gitUserEmail} tip={t.profiles.gitUserEmailTip} />
              <Input
                className="font-mono"
                type="email"
                value={form.gitUserEmail}
                placeholder="alice@example.com"
                onChange={(e) => setForm((prev) => ({ ...prev, gitUserEmail: e.target.value }))}
              />
            </div>

            <div className="flex items-center justify-between gap-3 pt-1">
              <span className="text-[12px] font-medium text-foreground/85">
                {t.profiles.badgeColor}
              </span>
              <div className="flex items-center gap-2">
                {PROFILE_COLORS.map((c) => (
                  <button
                    key={c}
                    type="button"
                    aria-label={zh ? `选择标签颜色 ${c}` : `Select badge color ${c}`}
                    aria-pressed={form.color === c}
                    onClick={() => setForm((prev) => ({ ...prev, color: c }))}
                    className={cn(
                      "h-5 w-5 rounded-full transition-transform cursor-pointer",
                      form.color === c
                        ? "scale-110 ring-2 ring-foreground ring-offset-2 ring-offset-card"
                        : "opacity-75 hover:opacity-100",
                    )}
                    style={{ backgroundColor: c }}
                  />
                ))}
              </div>
            </div>
          </div>
        )}

        {/* Tab 2: SSH Connection */}
        {activeTab === "ssh" && (
          <div className="space-y-3.5">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-1.5">
                <span className="text-[11.5px] font-medium text-muted-foreground">
                  {t.profiles.secEndpoints}
                </span>
                <InfoTip content={t.profiles.secEndpointsTip} />
              </div>
              <div className="flex items-center gap-1.5">
                {mergeableCount > 0 && (
                  <Button variant="subtle" size="xs" onClick={handleMergeDuplicateEndpoints}>
                    <GitMerge className="h-3 w-3" />
                    {t.profiles.mergeEndpoints}
                  </Button>
                )}
                <Button
                  variant="outline"
                  size="xs"
                  onClick={() => {
                    const ep = makeBlankEndpoint();
                    setForm((prev) => ({ ...prev, endpoints: [...prev.endpoints, ep] }));
                    setExpandedEndpoints((prev) => ({ ...prev, [ep.id]: true }));
                  }}
                >
                  <Plus className="h-3 w-3" />
                  {t.profiles.addEndpoint}
                </Button>
              </div>
            </div>

            {form.endpoints.length === 1 ? (
              renderEndpointEditor(form.endpoints[0])
            ) : (
              <div className="space-y-2">
                {form.endpoints.map((ep, idx) => {
                  const hostConflict = ep.isDefaultHost
                    ? checkHostConflict(ep.hostname, ep.id)
                    : null;
                  const aliasConflicts = ep.aliases.filter((a) =>
                    Boolean(checkHostConflict(a, ep.id)),
                  );
                  const hasConflict = Boolean(hostConflict) || aliasConflicts.length > 0;
                  const isOpen = Boolean(expandedEndpoints[ep.id]);
                  const hostDisplay = ep.hostname.trim()
                    ? ep.port !== 22
                      ? `${ep.hostname.trim()}:${ep.port}`
                      : ep.hostname.trim()
                    : zh
                      ? "未填写服务器"
                      : "No host";
                  const cleanAliases = ep.aliases
                    .map((a) => a.trim())
                    .filter((a) => a && a.toLowerCase() !== ep.hostname.trim().toLowerCase());
                  const keyLabel = ep.keyId || ep.keyPath.split(/[\\/]/).pop() || "";

                  return (
                    <div
                      key={ep.id}
                      className={cn(
                        "overflow-hidden rounded-[9px] border bg-muted/20 transition-colors",
                        hasConflict ? "border-destructive/50" : "border-border",
                      )}
                    >
                      <div className="flex items-center justify-between gap-2 px-3 py-2.5">
                        <button
                          type="button"
                          aria-expanded={isOpen}
                          onClick={() =>
                            setExpandedEndpoints((prev) => ({ ...prev, [ep.id]: !prev[ep.id] }))
                          }
                          className="flex min-w-0 flex-1 items-center gap-2 text-left cursor-pointer"
                        >
                          {isOpen ? (
                            <ChevronDown className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                          ) : (
                            <ChevronRight className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                          )}
                          <PlatformIcon
                            platform={ep.platform}
                            className="h-3.5 w-3.5 shrink-0 text-muted-foreground"
                          />
                          <span className="truncate font-mono text-[12px] font-medium text-foreground">
                            {hostDisplay}
                          </span>
                          {ep.isDefaultHost && (
                            <Badge variant="info" className="shrink-0">
                              {t.profiles.defaultHostBadge}
                            </Badge>
                          )}
                          {cleanAliases.length > 0 && (
                            <span className="truncate rounded bg-muted px-1.5 py-[1px] font-mono text-[10.5px] text-muted-foreground">
                              {cleanAliases.length === 1
                                ? cleanAliases[0]
                                : `${cleanAliases[0]} +${cleanAliases.length - 1}`}
                            </span>
                          )}
                          {!isOpen && keyLabel && (
                            <span className="hidden sm:inline truncate font-mono text-[10.5px] text-muted-foreground/75">
                              · {keyLabel}
                            </span>
                          )}
                          {hasConflict && (
                            <Badge variant="destructive" className="shrink-0">
                              {t.profiles.conflictBadge}
                            </Badge>
                          )}
                        </button>
                        <Button
                          variant="ghost"
                          size="icon-sm"
                          className="shrink-0 text-muted-foreground hover:text-destructive"
                          aria-label={`${t.profiles.removeEndpoint} #${idx + 1}`}
                          title={`${t.profiles.removeEndpoint} #${idx + 1}`}
                          onClick={() =>
                            setForm((prev) => ({
                              ...prev,
                              endpoints: prev.endpoints.filter((e) => e.id !== ep.id),
                              scopes: prev.scopes.map((s) =>
                                s.endpointId === ep.id ? { ...s, endpointId: null } : s,
                              ),
                            }))
                          }
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </Button>
                      </div>
                      {isOpen && (
                        <div className="border-t border-border bg-card/55 px-3.5 py-3.5">
                          {renderEndpointEditor(ep)}
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        )}

        {/* Tab 3: Auto-Match Repositories */}
        {activeTab === "scopes" && (
          <div className="space-y-3.5">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-1.5">
                <span className="text-[11.5px] font-medium text-muted-foreground">
                  {t.profiles.secScopes}
                </span>
                <InfoTip content={t.profiles.secScopesTip} />
              </div>
              <div className="flex items-center gap-1.5">
                {mergeableScopeCount > 0 && (
                  <Button variant="subtle" size="xs" onClick={handleMergeCompatibleScopes}>
                    <GitMerge className="h-3 w-3" />
                    {zh ? "合并同类规则" : "Merge Similar"}
                  </Button>
                )}
                <Button
                  variant="outline"
                  size="xs"
                  onClick={() => {
                    const created = makeBlankScope(form.endpoints[0]?.id ?? null, "owner_group");
                    setForm((prev) => ({ ...prev, scopes: [...prev.scopes, created] }));
                    setExpandedScopes((prev) => ({ ...prev, [created.id]: true }));
                  }}
                >
                  <Plus className="h-3 w-3" />
                  {t.profiles.addScope}
                </Button>
              </div>
            </div>

            {form.scopes.length === 0 ? (
              <div className="rounded-[9px] border border-dashed border-border px-4 py-8 text-center text-[12px] text-muted-foreground">
                {t.profiles.noScopeHint}
              </div>
            ) : form.scopes.length === 1 ? (
              <div className={cn(!form.scopes[0].enabled && "opacity-60")}>
                {renderScopeEditor(form.scopes[0], true)}
              </div>
            ) : (
              <div className="space-y-2">
                {form.scopes.map((sc) => {
                  const isOpen = Boolean(expandedScopes[sc.id]);
                  const ScopeIcon =
                    sc.kind === "gitdir"
                      ? Folder
                      : sc.kind === "owner_group"
                        ? Users
                        : sc.kind === "all_host"
                          ? Globe
                          : sc.kind === "single_repo"
                            ? GitBranch
                            : AtSign;
                  const shortKindLabel =
                    sc.kind === "gitdir"
                      ? zh
                        ? "本地文件夹"
                        : "Folder"
                      : sc.kind === "owner_group"
                        ? zh
                          ? "仓库归属"
                          : "Repo Owner"
                        : sc.kind === "all_host"
                          ? zh
                            ? "整台服务器"
                            : "Entire Host"
                          : sc.kind === "single_repo"
                            ? zh
                              ? "单个仓库"
                              : "Single Repo"
                            : zh
                              ? "SSH 别名"
                              : "SSH Alias";
                  const previewText =
                    sc.kind === "all_host"
                      ? zh
                        ? "全部仓库"
                        : "All repos"
                      : sc.kind === "alias_only"
                        ? zh
                          ? "全部别名仓库"
                          : "Alias repos"
                        : sc.values.length === 0
                          ? zh
                            ? "未填写"
                            : "Empty"
                          : sc.values[0];
                  const extraCount =
                    sc.kind === "owner_group" ||
                    sc.kind === "single_repo" ||
                    sc.kind === "gitdir"
                      ? Math.max(0, sc.values.length - 1)
                      : 0;

                  return (
                    <div
                      key={sc.id}
                      className={cn(
                        "overflow-hidden rounded-[9px] border border-border bg-muted/20 transition-opacity",
                        !sc.enabled && "opacity-60",
                      )}
                    >
                      <div className="flex items-center justify-between gap-2 px-3 py-2">
                        <button
                          type="button"
                          aria-expanded={isOpen}
                          onClick={() =>
                            setExpandedScopes((prev) => ({ ...prev, [sc.id]: !prev[sc.id] }))
                          }
                          className="flex min-w-0 flex-1 items-center gap-2 text-left cursor-pointer"
                        >
                          {isOpen ? (
                            <ChevronDown className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                          ) : (
                            <ChevronRight className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                          )}
                          <ScopeIcon className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                          <span className="shrink-0 text-[12px] font-medium text-foreground">
                            {shortKindLabel}
                          </span>
                          <span
                            className={cn(
                              "truncate text-[11px] text-muted-foreground",
                              sc.values.length > 0 && "font-mono",
                            )}
                            title={sc.values.join(", ") || undefined}
                          >
                            {previewText}
                          </span>
                          {extraCount > 0 && (
                            <span className="shrink-0 rounded bg-muted px-1.5 py-[1px] font-mono text-[10.5px] text-muted-foreground tabular-nums">
                              +{extraCount}
                            </span>
                          )}
                        </button>
                        <div className="flex shrink-0 items-center gap-1">
                          <Switch
                            checked={sc.enabled}
                            aria-label={zh ? `切换规则 ${shortKindLabel}` : `Toggle ${shortKindLabel} scope`}
                            onCheckedChange={(v) => updateScope(sc.id, { enabled: v })}
                          />
                          <Button
                            variant="ghost"
                            size="icon-sm"
                            aria-label={zh ? `删除规则 ${shortKindLabel}` : `Remove ${shortKindLabel} scope`}
                            title={t.common.delete}
                            className="text-muted-foreground hover:text-destructive"
                            onClick={() =>
                              setForm((prev) => ({
                                ...prev,
                                scopes: prev.scopes.filter((x) => x.id !== sc.id),
                              }))
                            }
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                          </Button>
                        </div>
                      </div>
                      {isOpen && (
                        <div className="border-t border-border bg-card/55 px-3.5 py-3">
                          {renderScopeEditor(sc, false)}
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        )}

        {/* Tab 4: Advanced */}
        {activeTab === "advanced" && (
          <div className="space-y-4">
            {/* Profile ID */}
            <div>
              <FieldLabel label={t.profiles.profileId} tip={t.profiles.profileIdHint} />
              <div className="flex h-[32px] w-full items-center overflow-hidden rounded-[7px] border border-input bg-card shadow-[inset_0_1px_1.5px_rgba(0,0,0,0.03)] dark:shadow-[inset_0_1px_2px_rgba(0,0,0,0.22)] focus-within:border-foreground/30 focus-within:ring-2 focus-within:ring-ring transition-colors">
                <span className="flex h-full shrink-0 items-center border-r border-border bg-muted/55 px-2.5 font-mono text-[11px] text-muted-foreground select-none">
                  ~/.gitconfig.d/
                </span>
                <input
                  type="text"
                  spellCheck={false}
                  value={form.id}
                  placeholder={slugifyId(form.name || "profile")}
                  onChange={(e) => {
                    setIdTouched(true);
                    setForm((prev) => ({ ...prev, id: e.target.value }));
                  }}
                  className="h-full min-w-0 flex-1 bg-transparent px-2.5 font-mono text-[12px] text-foreground placeholder:text-muted-foreground/50 focus:outline-none"
                />
              </div>
            </div>

            <div className="h-px bg-border/80" />

            {/* Multi-account routing strategy */}
            <div>
              <FieldLabel label={t.profiles.secStrategy} tip={t.profiles.secStrategyTip} />
              <div className="grid gap-2.5 sm:grid-cols-2">
                {(
                  [
                    {
                      id: "ssh_alias",
                      title: t.profiles.strategyAlias,
                      desc: t.profiles.strategyAliasDesc,
                    },
                    {
                      id: "ssh_command",
                      title: t.profiles.strategyCommand,
                      desc: t.profiles.strategyCommandDesc,
                    },
                  ] as const
                ).map((opt) => (
                  <button
                    key={opt.id}
                    type="button"
                    onClick={() => setForm((prev) => ({ ...prev, routeStrategy: opt.id }))}
                    className={cn(
                      "rounded-[9px] border p-3 text-left transition-all cursor-pointer",
                      form.routeStrategy === opt.id
                        ? "border-foreground/35 bg-muted/65 surface-control"
                        : "border-border bg-card hover:bg-accent/45",
                    )}
                  >
                    <div className="text-[12px] font-medium">{opt.title}</div>
                    <p className="mt-1 text-[11px] leading-relaxed text-muted-foreground">
                      {opt.desc}
                    </p>
                  </button>
                ))}
              </div>
            </div>

            <div className="h-px bg-border/80" />

            {/* SSH Commit Signing */}
            <div className="space-y-2.5">
              <div className="flex items-center justify-between gap-3 rounded-[8px] border border-border/80 bg-muted/25 px-3 py-2.5">
                <div className="flex items-center gap-1.5 min-w-0">
                  <span className="text-[12px] text-foreground/90">{t.profiles.signCommits}</span>
                  <InfoTip content={t.profiles.signCommitsDesc} />
                </div>
                <Switch
                  checked={Boolean(form.signCommits)}
                  aria-label={t.profiles.signCommits}
                  onCheckedChange={(v) => setForm((prev) => ({ ...prev, signCommits: v }))}
                />
              </div>
              {form.signCommits && (
                <div>
                  <Label>{t.profiles.signingKeyPath}</Label>
                  <Input
                    className="font-mono text-[11.5px]"
                    value={form.signingKeyPath ?? ""}
                    placeholder={
                      form.endpoints[0]?.keyPath
                        ? `${form.endpoints[0].keyPath}.pub`
                        : "~/.ssh/id_ed25519.pub"
                    }
                    onChange={(e) =>
                      setForm((prev) => ({
                        ...prev,
                        signingKeyPath: e.target.value.trim() || null,
                      }))
                    }
                  />
                </div>
              )}
            </div>
          </div>
        )}
      </div>
    </Drawer>
  );
}
