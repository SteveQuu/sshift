import { useEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  AlertTriangle,
  ArrowRight,
  CheckCircle2,
  Copy,
  FileCode2,
  FolderGit2,
  FolderPlus,
  Globe,
  KeyRound,
  Lock,
  Pencil,
  Play,
  Search,
  Server,
  ShieldCheck,
  Trash2,
  User,
  Wrench,
  X,
} from "lucide-react";
import { AliasChipList } from "@/components/OverflowList";
import { PlatformBadge } from "@/components/PlatformIcon";
import { Badge, Button, Card, Input, Modal, Select, Switch } from "@/components/ui";
import { api } from "@/lib/ipc";
import {
  PLATFORM_PRESETS,
  buildSshCommandPreview,
  cn,
  copyToClipboard,
  formatRelativeTime,
  isEndpointSynced,
  matchSshKeyMeta,
  parseBackendError,
  pickDirectory,
  uid,
} from "@/lib/utils";
import { useAppStore, useI18n } from "@/stores/appStore";
import type {
  GitIncludeRule,
  MatchScope,
  PlatformKind,
  Profile,
  SshEndpoint,
  SshKeyMeta,
  ValidationIssue,
} from "@/types/models";

type DetailTab = "identity" | "hosts" | "matching" | "diagnostics";

function getProfileMonogram(profile: Profile): string {
  const firstPlatform = profile.endpoints[0]?.platform;
  if (firstPlatform === "github") return "GH";
  if (firstPlatform === "gitlab") return "GL";
  if (firstPlatform === "gitee") return "GT";
  if (firstPlatform === "bitbucket") return "BB";
  const cleaned = profile.name.trim();
  if (!cleaned) return "ID";
  const ascii = cleaned.replace(/[^A-Za-z0-9]/g, "");
  if (ascii.length >= 2) return ascii.slice(0, 2).toUpperCase();
  return cleaned.slice(0, 2).toUpperCase();
}

function normalizeGitdirPath(raw: string, homeDir?: string): string {
  let p = raw.trim().replace(/^"+|"+$/g, "").replace(/\\/g, "/");
  if (!p) return "";
  if (homeDir) {
    const normHome = homeDir.replace(/\\/g, "/").replace(/\/+$/, "");
    if (normHome && (p === normHome || p.startsWith(`${normHome}/`))) {
      p = `~${p.slice(normHome.length)}`;
    }
  }
  if (!p.endsWith("/") && !p.endsWith("*")) p += "/";
  return p;
}

function toRustGitdirNorm(raw: string): string {
  const s = raw.trim().replace(/^"+|"+$/g, "").replace(/\\/g, "/");
  if (!s) return "";
  return s.endsWith("/") || s.endsWith("*") ? s : `${s}/`;
}

function quoteSshPath(path: string): string {
  const trimmed = path.trim().replace(/^"+|"+$/g, "");
  if (/[\s"]/.test(trimmed)) {
    return `"${trimmed.replace(/"/g, '\\"')}"`;
  }
  return trimmed;
}

function isSshCommandOnlyEndpoint(profile: Profile, ep: SshEndpoint): boolean {
  const hasAlias = ep.aliases.some((a) => a.trim().length > 0);
  return profile.routeStrategy === "ssh_command" && !ep.isDefaultHost && !hasAlias;
}

function buildSshConfigPreview(
  profile: Profile,
  ep: SshEndpoint,
  os?: string,
  zh = false,
): string {
  if (!profile.enabled) {
    return zh
      ? "# 该账号已停用（不会写入 ~/.ssh/config）"
      : "# Profile is disabled (not written to ~/.ssh/config)";
  }
  const hn = ep.hostname.trim();
  const hostTokens: string[] = [];
  const seen = new Set<string>();
  if (ep.isDefaultHost && hn) {
    seen.add(hn.toLowerCase());
    hostTokens.push(hn);
  }
  const cleanAliases: string[] = [];
  for (const a of ep.aliases) {
    const t = a.trim();
    if (t && !seen.has(t.toLowerCase())) {
      seen.add(t.toLowerCase());
      hostTokens.push(t);
      cleanAliases.push(t);
    }
  }
  if (profile.routeStrategy === "ssh_command" && !ep.isDefaultHost && cleanAliases.length === 0) {
    const cmd = buildSshCommandPreview(ep.keyPath, ep.port);
    if (!cmd) {
      return zh
        ? `# 通过 ~/.gitconfig.d/${profile.id} 的 core.sshCommand 路由（不会写入 ~/.ssh/config）\n# 请先选择 SSH 私钥以生成 core.sshCommand`
        : `# Routed via ~/.gitconfig.d/${profile.id} core.sshCommand (not written to ~/.ssh/config)\n# Select an SSH private key to emit core.sshCommand`;
    }
    const escaped = cmd.replace(/\\/g, "\\\\").replace(/"/g, '\\"');
    return [
      zh
        ? `# 通过 ~/.gitconfig.d/${profile.id} 路由（不会写入 ~/.ssh/config）`
        : `# Routed via ~/.gitconfig.d/${profile.id} (not written to ~/.ssh/config)`,
      "[core]",
      `    sshCommand = "${escaped}"`,
    ].join("\n");
  }
  if (hostTokens.length === 0) {
    if (!hn) {
      return zh
        ? "# 填写服务器地址后将在此生成 ~/.ssh/config Host 配置"
        : "# HostName is required to generate an ~/.ssh/config Host block";
    }
    hostTokens.push(hn);
  }
  const lines = [
    `Host ${hostTokens.join(" ")}`,
    `    HostName ${hn || "—"}`,
    `    User ${ep.user.trim() || "git"}`,
  ];
  if (ep.port && ep.port !== 22) {
    lines.push(`    Port ${ep.port}`);
  }
  if (ep.keyPath.trim()) {
    lines.push(`    IdentityFile ${quoteSshPath(ep.keyPath)}`);
  }
  if (ep.identitiesOnly) {
    lines.push("    IdentitiesOnly yes");
  }
  if (ep.addKeysToAgent) {
    lines.push("    AddKeysToAgent yes");
  }
  if (os === "macos" && ep.useKeychain) {
    lines.push("    IgnoreUnknown UseKeychain");
    lines.push("    UseKeychain yes");
  }
  if (ep.proxyJump?.trim()) {
    lines.push(`    ProxyJump ${ep.proxyJump.trim()}`);
  }
  if (ep.proxyCommand?.trim()) {
    lines.push(`    ProxyCommand ${ep.proxyCommand.trim()}`);
  }
  return lines.join("\n");
}

function KeyValueCell({
  label,
  value,
  sub,
  mono = false,
  className,
}: {
  label: string;
  value: React.ReactNode;
  sub?: string;
  mono?: boolean;
  className?: string;
}) {
  return (
    <div className={cn("min-w-0 px-4 py-3", className)}>
      <div className="text-[11px] font-medium text-muted-foreground">{label}</div>
      <div
        className={cn(
          "mt-1 text-[12.5px] font-medium text-foreground break-words",
          mono && "font-mono text-[12px]",
        )}
      >
        {value}
      </div>
      {sub && (
        <div className="mt-0.5 text-[11px] text-muted-foreground break-words">{sub}</div>
      )}
    </div>
  );
}

export function ProfileWorkbench({
  allProfilesCount,
  filteredProfiles,
  selectedId,
  onSelect,
  searchQuery,
  onSearchChange,
  statusFilter,
  onStatusFilterChange,
  platformFilter,
  onPlatformFilterChange,
  availablePlatforms,
  hasActiveFilter,
  onResetFilters,
  findPubKeyForProfile,
  mutateDisabled,
  mutateTip,
  uncommittedTestTip,
  onEditProfile,
  onDeleteProfile,
  onToggleEnabled,
  onRunProfileTest,
  onCopyPub,
}: {
  allProfilesCount: number;
  filteredProfiles: Profile[];
  selectedId: string | null;
  onSelect: (id: string) => void;
  searchQuery: string;
  onSearchChange: (q: string) => void;
  statusFilter: "all" | "enabled" | "disabled";
  onStatusFilterChange: (v: "all" | "enabled" | "disabled") => void;
  platformFilter: "all" | PlatformKind;
  onPlatformFilterChange: (v: "all" | PlatformKind) => void;
  availablePlatforms: PlatformKind[];
  hasActiveFilter: boolean;
  onResetFilters: () => void;
  findPubKeyForProfile: (profile: Profile) => SshKeyMeta | undefined;
  mutateDisabled: boolean;
  mutateTip?: string;
  uncommittedTestTip: string;
  onEditProfile: (profile: Profile) => void;
  onDeleteProfile: (profile: Profile) => void;
  onToggleEnabled: (profile: Profile, enabled: boolean) => void;
  onRunProfileTest: (profile: Profile) => void;
  onCopyPub: (profile: Profile) => void;
}) {
  const { zh, t } = useI18n();
  const committed = useAppStore((s) => s.committedConfig);
  const draft = useAppStore((s) => s.draftConfig);
  const keys = useAppStore((s) => s.keys);
  const health = useAppStore((s) => s.health);
  const compiledRules = useAppStore((s) => s.compiledRules);
  const issues = useAppStore((s) => s.issues);
  const lastTests = useAppStore((s) => s.lastTests);
  const testingEndpoints = useAppStore((s) => s.testingEndpoints);
  const testingAll = useAppStore((s) => s.testingAll);
  const scanResult = useAppStore((s) => s.scanResult);
  const applying = useAppStore((s) => s.applying);
  const terminalOpen = useAppStore((s) => s.terminalOpen);
  const terminalCollapsed = useAppStore((s) => s.terminalCollapsed);
  const terminalHeight = useAppStore((s) => s.terminalHeight);
  const commitOrStage = useAppStore((s) => s.commitOrStage);
  const testEndpoint = useAppStore((s) => s.testEndpoint);
  const inspectEndpointTest = useAppStore((s) => s.inspectEndpointTest);
  const navigateToKey = useAppStore((s) => s.navigateToKey);
  const navigateToRepos = useAppStore((s) => s.navigateToRepos);
  const setPage = useAppStore((s) => s.setPage);
  const loadBootstrap = useAppStore((s) => s.loadBootstrap);
  const addToast = useAppStore((s) => s.addToast);

  const [detailTab, setDetailTab] = useState<DetailTab>("identity");
  const [fixingKeyId, setFixingKeyId] = useState<string | null>(null);
  const [pendingRemoveRule, setPendingRemoveRule] = useState<
    | { kind: "dir"; profile: Profile; scopeId: string; dir: string }
    | { kind: "custom"; profile: Profile; ruleId: string; pattern: string }
    | null
  >(null);
  const tabButtonRefs = useRef<Partial<Record<DetailTab, HTMLButtonElement | null>>>({});

  const selectedProfile = useMemo(() => {
    if (filteredProfiles.length === 0) return null;
    return filteredProfiles.find((p) => p.id === selectedId) ?? filteredProfiles[0];
  }, [filteredProfiles, selectedId]);

  useEffect(() => {
    if (selectedProfile && selectedProfile.id !== selectedId) {
      onSelect(selectedProfile.id);
    }
  }, [selectedProfile, selectedId, onSelect]);

  const resolveKeyMeta = (ep: SshEndpoint): SshKeyMeta | undefined =>
    matchSshKeyMeta(keys, ep.keyId, ep.keyPath, {
      os: health?.os,
      homeDir: health?.homeDir,
    });

  const handleQuickAddDirectory = async (profile: Profile) => {
    if (mutateDisabled) return;
    let picked: string | null = null;
    try {
      picked = await pickDirectory(
        zh ? `为「${profile.name}」选择自动匹配目录` : `Pick directory for ${profile.name}`,
      );
    } catch (err) {
      addToast("error", parseBackendError(err).message);
      return;
    }
    if (!picked) return;
    const liveState = useAppStore.getState();
    const homeDir = liveState.health?.homeDir;
    const normalized = normalizeGitdirPath(picked, homeDir);
    if (!normalized) return;

    const next = structuredClone(liveState.draftConfig);
    const target = next.profiles.find((p) => p.id === profile.id);
    if (!target) return;

    const existingDirs = new Set(
      target.scopes
        .filter((sc) => sc.kind === "gitdir")
        .flatMap((sc) =>
          sc.values
            .map((v) => normalizeGitdirPath(v, homeDir).toLowerCase())
            .filter(Boolean),
        ),
    );
    if (existingDirs.has(normalized.toLowerCase())) {
      addToast(
        "info",
        zh ? `目录 ${normalized} 已在匹配规则中` : `Directory ${normalized} is already configured`,
      );
      return;
    }

    const existingGitdirScope = target.scopes.find((sc) => sc.kind === "gitdir" && sc.enabled);
    if (existingGitdirScope) {
      existingGitdirScope.values.push(normalized);
    } else {
      const newScope: MatchScope = {
        id: uid("scope"),
        endpointId: null,
        kind: "gitdir",
        values: [normalized],
        protocols: [],
        caseInsensitiveVariants: false,
        autoRewriteUrl: false,
        enabled: true,
      };
      target.scopes.push(newScope);
    }

    await commitOrStage({
      nextConfig: next,
      reason: zh
        ? `为「${target.name}」添加自动匹配目录 ${normalized}`
        : `Add auto-match directory ${normalized} to ${target.name}`,
    });
  };

  const handleRemoveDirectory = async (profile: Profile, scopeId: string, dirValue: string) => {
    if (mutateDisabled) return;
    const next = structuredClone(useAppStore.getState().draftConfig);
    const target = next.profiles.find((p) => p.id === profile.id);
    if (!target) return;

    target.scopes = target.scopes
      .map((sc) => {
        if (sc.id !== scopeId) return sc;
        return {
          ...sc,
          values: sc.values.filter((v) => v !== dirValue),
        };
      })
      .filter((sc) => sc.kind !== "gitdir" || sc.values.length > 0);

    await commitOrStage({
      nextConfig: next,
      reason: zh
        ? `从「${target.name}」移除匹配目录 ${dirValue}`
        : `Remove matched directory ${dirValue} from ${target.name}`,
    });
  };

  const handleRemoveCustomGitdirRule = async (
    profile: Profile,
    ruleId: string,
    pattern: string,
  ) => {
    if (mutateDisabled) return;
    const next = structuredClone(useAppStore.getState().draftConfig);
    next.customRules = next.customRules.filter((r) => r.id !== ruleId);
    await commitOrStage({
      nextConfig: next,
      reason: zh
        ? `从「${profile.name}」移除自定义目录规则 ${pattern}`
        : `Remove custom directory rule ${pattern} from ${profile.name}`,
    });
  };

  const handleFixKeyPerm = async (k: SshKeyMeta) => {
    setFixingKeyId(k.id);
    try {
      await api.fixKeyPermissions(k.id);
      await loadBootstrap({ preserveDraft: true });
      addToast(
        "success",
        zh ? `已修复 ${k.filename} 权限为 0600` : `Fixed permissions on ${k.filename} (0600)`,
      );
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    } finally {
      setFixingKeyId(null);
    }
  };

  const renderDetail = (p: Profile) => {
    const primaryEp = p.endpoints[0] ?? null;
    const primaryKeyMeta = primaryEp ? resolveKeyMeta(primaryEp) : undefined;
    const primaryTarget = primaryEp
      ? primaryEp.isDefaultHost
        ? primaryEp.hostname
        : primaryEp.aliases[0] || primaryEp.hostname
      : "";
    const endpointTests = p.endpoints.map((ep) => ({
      ep,
      target: ep.isDefaultHost ? ep.hostname : ep.aliases[0] || ep.hostname,
      res: lastTests[ep.id],
    }));
    const failedEndpointTest = endpointTests.find((x) => x.res && !x.res.success) ?? null;
    const passedEndpointCount = endpointTests.filter((x) => x.res?.success).length;
    const spotlightEndpointTest =
      failedEndpointTest ?? endpointTests.find((x) => Boolean(x.res)) ?? null;
    const debugEndpointTarget =
      failedEndpointTest ?? (primaryEp ? { ep: primaryEp, target: primaryTarget } : null);
    const anyTesting = testingAll || p.endpoints.some((e) => testingEndpoints[e.id]);
    const allEndpointsSynced =
      p.endpoints.length > 0 &&
      p.endpoints.every((e) => isEndpointSynced(committed.profiles, p, e));
    const isFallback =
      draft.protectionMode === "default_fallback" && draft.defaultProfileId === p.id;
    const pRules: GitIncludeRule[] = compiledRules.filter((r) => r.profileId === p.id);
    const activeRules = pRules.filter((r) => r.enabled);
    const pIssues: ValidationIssue[] = issues.filter(
      (i) => i.profileId === p.id && (i.severity === "error" || i.severity === "warning"),
    );
    const pubKeyMeta = findPubKeyForProfile(p);
    const repoCount = scanResult?.profileRepoCounts[p.id] ?? 0;

    // Collect unique keys explicitly configured on this profile's endpoints
    const profileKeys: Array<{
      id: string;
      keyPath: string;
      meta?: SshKeyMeta;
      endpoints: SshEndpoint[];
    }> = [];
    for (const ep of p.endpoints) {
      if (!ep.keyId.trim() && !ep.keyPath.trim()) continue;
      const meta = resolveKeyMeta(ep);
      const idKey = meta?.id || ep.keyPath.trim() || ep.keyId.trim();
      const existing = profileKeys.find((item) => item.id === idKey);
      if (existing) {
        existing.endpoints.push(ep);
      } else {
        profileKeys.push({
          id: idKey,
          keyPath: meta?.displayPath || ep.keyPath.trim() || ep.keyId.trim(),
          meta,
          endpoints: [ep],
        });
      }
    }

    // Collect gitdir entries (scope + custom rules) & remote rules cleanly
    const disabledRuleSet = new Set(draft.disabledRuleConditions);
    const gitdirItems = p.scopes
      .filter((sc) => sc.kind === "gitdir")
      .flatMap((sc) =>
        sc.values
          .map((v) => v.trim())
          .filter(Boolean)
          .map((value) => {
            const norm = toRustGitdirNorm(value);
            const cond = `gitdir/i:${norm}`;
            const sortKey = `${p.id}::${cond}`;
            const enabled =
              p.enabled &&
              sc.enabled &&
              !disabledRuleSet.has(cond) &&
              !disabledRuleSet.has(sortKey);
            return {
              scopeId: sc.id,
              value,
              enabled,
            };
          }),
      );
    const customGitdirRules = pRules.filter((r) => r.kind === "gitdir" && !r.scopeId);
    const remoteRules = pRules.filter((r) => r.kind === "remote_url");
    const totalGitdirCount = gitdirItems.length + customGitdirRules.length;
    const matchingRowCount = totalGitdirCount + remoteRules.length;

    // 4 Diagnostic checks for Tab 4
    const keyPermBad = profileKeys.find((item) => item.meta?.hasPrivateKey && !item.meta.permissionOk);
    const keyMissingOrPubOnly = profileKeys.find((item) => !item.meta || !item.meta.hasPrivateKey);
    const keyPermOk =
      profileKeys.length > 0 &&
      profileKeys.every((item) => Boolean(item.meta?.hasPrivateKey && item.meta.permissionOk));
    const okKeyMeta = profileKeys[0]?.meta ?? primaryKeyMeta;
    const anyAgentLoaded = profileKeys.some((item) => item.meta?.inSshAgent);
    const configClean = p.enabled && allEndpointsSynced && pIssues.length === 0;
    const hasDiagnosticAlert =
      Boolean(keyPermBad) ||
      Boolean(keyMissingOrPubOnly) ||
      pIssues.some((i) => i.severity === "error") ||
      Boolean(failedEndpointTest);

    const tabs: Array<{
      id: DetailTab;
      label: string;
      icon: React.ComponentType<{ className?: string }>;
      badge?: string;
      dot?: "danger" | "warning";
    }> = [
      {
        id: "identity",
        label: zh ? "账号与密钥" : "Identity & Keys",
        icon: KeyRound,
      },
      {
        id: "hosts",
        label: zh ? "SSH Host 配置" : "SSH Host Config",
        icon: Server,
        badge: p.endpoints.length > 1 ? String(p.endpoints.length) : undefined,
      },
      {
        id: "matching",
        label: zh ? "自动匹配规则" : "Auto-Matching",
        icon: FolderGit2,
        badge: matchingRowCount > 0 ? String(matchingRowCount) : undefined,
      },
      {
        id: "diagnostics",
        label: zh ? "连接诊断" : "Diagnostics",
        icon: Activity,
        dot: hasDiagnosticAlert ? "danger" : undefined,
      },
    ];

    return (
      <div className="min-w-0 flex-1 space-y-4">
        {/* Hero Header */}
        <Card className="p-5 space-y-4">
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div className="flex items-start gap-3.5 min-w-0 flex-1">
              <div
                className="flex h-11 w-11 shrink-0 items-center justify-center rounded-[11px] font-mono text-[14px] font-bold tracking-tight text-white shadow-xs"
                style={{ backgroundColor: p.color }}
              >
                {getProfileMonogram(p)}
              </div>
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-2">
                  <h2 className="text-[18px] font-semibold tracking-[-0.02em] text-foreground truncate">
                    {p.name}
                  </h2>
                  {!p.enabled ? (
                    <Badge variant="outline">{zh ? "已停用" : "Disabled"}</Badge>
                  ) : !allEndpointsSynced && p.endpoints.length > 0 ? (
                    <Badge variant="warning">{zh ? "待应用" : "Pending"}</Badge>
                  ) : spotlightEndpointTest?.res ? (
                    <button
                      type="button"
                      onClick={() =>
                        inspectEndpointTest(
                          p.id,
                          spotlightEndpointTest.ep.id,
                          spotlightEndpointTest.target,
                        )
                      }
                      title={
                        zh ? "点击在实时测试终端查看输出" : "Click to inspect test terminal output"
                      }
                      className="cursor-pointer"
                    >
                      <Badge variant={failedEndpointTest ? "destructive" : "success"}>
                        {failedEndpointTest ? (
                          <AlertTriangle className="h-3 w-3" />
                        ) : (
                          <CheckCircle2 className="h-3 w-3" />
                        )}
                        {failedEndpointTest
                          ? p.endpoints.length > 1
                            ? `${zh ? "部分失败" : "Failed"} · ${failedEndpointTest.target}`
                            : zh
                              ? "连接失败"
                              : "Failed"
                          : p.endpoints.length > 1
                            ? `${zh ? "已连接" : "Connected"} ${passedEndpointCount}/${p.endpoints.length}`
                            : `${zh ? "已连接" : "Connected"} · ${spotlightEndpointTest.res.latencyMs}ms`}
                      </Badge>
                    </button>
                  ) : null}
                  {isFallback && <Badge variant="warning">{t.profiles.fallbackBadge}</Badge>}
                  {pIssues.length > 0 && (
                    <Badge
                      variant={pIssues.some((i) => i.severity === "error") ? "destructive" : "warning"}
                      title={pIssues.map((i) => (zh ? i.messageZh : i.messageEn)).join("\n")}
                    >
                      <AlertTriangle className="h-3 w-3" />
                      {t.profiles.conflictBadge}
                    </Badge>
                  )}
                </div>
                <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[12.5px] text-muted-foreground">
                  <span className="font-medium text-foreground/85">{p.gitUserName}</span>
                  <span className="font-mono text-[12px] break-words">{p.gitUserEmail}</span>
                  {p.endpoints.length > 1 && (
                    <span className="text-[11.5px] text-muted-foreground/80">
                      · {zh ? `${p.endpoints.length} 个连接端点` : `${p.endpoints.length} endpoints`}
                    </span>
                  )}
                </div>
              </div>
            </div>

            <div className="flex shrink-0 items-center gap-2">
              <Switch
                checked={p.enabled}
                disabled={mutateDisabled}
                title={mutateTip ?? (p.enabled ? t.common.disable : t.common.enable)}
                aria-label={`${p.name} ${p.enabled ? t.common.enabled : t.common.disabled}`}
                onCheckedChange={(v) => onToggleEnabled(p, v)}
              />
              <Button
                variant="outline"
                size="xs"
                disabled={mutateDisabled}
                title={mutateTip}
                onClick={() => onEditProfile(p)}
              >
                <Pencil className="h-3 w-3" />
                {t.common.edit}
              </Button>
              <Button
                variant="ghost"
                size="icon-sm"
                disabled={mutateDisabled}
                className="text-muted-foreground enabled:hover:text-red-500"
                title={mutateTip ?? t.common.delete}
                aria-label={t.common.delete}
                onClick={() => onDeleteProfile(p)}
              >
                <Trash2 className="h-3.5 w-3.5" />
              </Button>
            </div>
          </div>

          {/* Identity -> Key -> Host Visual Chain */}
          <div className="flex flex-wrap items-center gap-1.5 text-[11.5px]">
            <span className="inline-flex items-center gap-1.5 rounded-[7px] border border-border/80 bg-muted/45 px-2.5 py-1 font-mono text-foreground/90">
              <User className="h-3 w-3 text-muted-foreground" />
              <span className="truncate max-w-[180px]">{p.gitUserName}</span>
            </span>
            <ArrowRight className="h-3 w-3 shrink-0 text-muted-foreground/55" />
            {primaryKeyMeta ? (
              <button
                type="button"
                onClick={() => navigateToKey(primaryKeyMeta.id)}
                title={`${primaryKeyMeta.displayPath} · ${zh ? "点击跳转到 SSH 密钥页" : "Open in SSH Keys"}`}
                className="inline-flex items-center gap-1.5 rounded-[7px] border border-border/80 bg-muted/45 px-2.5 py-1 font-mono text-foreground/90 hover:border-foreground/30 hover:bg-accent transition-colors cursor-pointer"
              >
                <KeyRound className="h-3 w-3 text-muted-foreground" />
                <span className="truncate max-w-[210px]">{primaryKeyMeta.filename}</span>
                <span
                  className={cn(
                    "h-1.5 w-1.5 rounded-full shrink-0",
                    primaryKeyMeta.permissionOk ? "bg-emerald-500" : "bg-amber-500",
                  )}
                />
              </button>
            ) : (
              <span className="inline-flex items-center gap-1.5 rounded-[7px] border border-border/80 bg-muted/45 px-2.5 py-1 font-mono text-muted-foreground">
                <KeyRound className="h-3 w-3" />
                <span className="truncate max-w-[200px]">
                  {primaryEp?.keyId || primaryEp?.keyPath || (zh ? "未配置密钥" : "No key")}
                </span>
              </span>
            )}
            <ArrowRight className="h-3 w-3 shrink-0 text-muted-foreground/55" />
            {primaryTarget ? (
              <button
                type="button"
                onClick={async () => {
                  const ok = await copyToClipboard(primaryTarget);
                  if (ok) {
                    addToast("success", `${t.common.copied}: ${primaryTarget}`);
                  }
                }}
                title={zh ? "点击复制主机/别名" : "Click to copy host / alias"}
                className="inline-flex items-center gap-1.5 rounded-[7px] border border-border/80 bg-muted/45 px-2.5 py-1 font-mono text-foreground/90 hover:border-foreground/30 hover:bg-accent transition-colors cursor-pointer"
              >
                <Server className="h-3 w-3 text-muted-foreground" />
                <span className="truncate max-w-[220px]">{primaryTarget}</span>
              </button>
            ) : (
              <span className="inline-flex items-center gap-1.5 rounded-[7px] border border-border/80 bg-muted/45 px-2.5 py-1 font-mono text-muted-foreground">
                <Server className="h-3 w-3" />
                {zh ? "未配置主机" : "No host"}
              </span>
            )}
            {p.endpoints.length > 1 && (
              <button
                type="button"
                onClick={() => setDetailTab("hosts")}
                className="rounded-[7px] border border-border bg-background px-2 py-1 font-mono text-[11px] text-muted-foreground hover:text-foreground transition-colors cursor-pointer"
              >
                +{p.endpoints.length - 1} {zh ? "个端点" : "more"}
              </button>
            )}
          </div>

          {/* Primary Actions */}
          <div className="flex flex-wrap items-center gap-2 pt-0.5">
            <Button
              variant="outline"
              size="sm"
              disabled={!pubKeyMeta}
              title={!pubKeyMeta ? t.profiles.noPubKey : `${pubKeyMeta.filename}.pub`}
              onClick={() => onCopyPub(p)}
            >
              <Copy className="h-3.5 w-3.5" />
              {t.profiles.copyPub}
            </Button>
            <Button
              size="sm"
              disabled={
                anyTesting ||
                !p.enabled ||
                p.endpoints.length === 0 ||
                !allEndpointsSynced
              }
              title={
                !p.enabled
                  ? zh
                    ? "账号已停用，启用后可测试连接"
                    : "Enable profile to test connection"
                  : p.endpoints.length === 0
                    ? zh
                      ? "尚未配置 SSH 连接"
                      : "No SSH endpoint configured"
                    : !allEndpointsSynced
                      ? uncommittedTestTip
                      : undefined
              }
              onClick={() => onRunProfileTest(p)}
            >
              <Activity className={cn("h-3.5 w-3.5", anyTesting && "animate-pulse")} />
              {anyTesting
                ? zh
                  ? "测试连接中..."
                  : "Testing..."
                : zh
                  ? "测试 SSH 连接"
                  : "Test SSH Connection"}
            </Button>
            {scanResult && repoCount > 0 && (
              <Button
                variant="ghost"
                size="sm"
                onClick={() => navigateToRepos({ profileId: p.id })}
              >
                <FolderGit2 className="h-3.5 w-3.5" />
                {zh ? `关联仓库 (${repoCount})` : `Repos (${repoCount})`}
              </Button>
            )}
          </div>
        </Card>

        {/* Clean Underline Tab Navigation */}
        <div
          role="tablist"
          aria-label={zh ? "账号详情视图" : "Profile detail sections"}
          className="flex items-center gap-1 border-b border-border px-1 overflow-x-auto"
        >
          {tabs.map((tab, idx) => {
            const Icon = tab.icon;
            const active = detailTab === tab.id;
            return (
              <button
                key={tab.id}
                ref={(el) => {
                  tabButtonRefs.current[tab.id] = el;
                }}
                id={`profile-tab-${tab.id}`}
                role="tab"
                type="button"
                aria-selected={active}
                aria-controls={`profile-tabpanel-${tab.id}`}
                tabIndex={active ? 0 : -1}
                onClick={() => setDetailTab(tab.id)}
                onKeyDown={(e) => {
                  let nextIdx: number | null = null;
                  if (e.key === "ArrowRight") nextIdx = (idx + 1) % tabs.length;
                  else if (e.key === "ArrowLeft") nextIdx = (idx - 1 + tabs.length) % tabs.length;
                  else if (e.key === "Home") nextIdx = 0;
                  else if (e.key === "End") nextIdx = tabs.length - 1;
                  if (nextIdx !== null) {
                    e.preventDefault();
                    const nextTab = tabs[nextIdx].id;
                    setDetailTab(nextTab);
                    tabButtonRefs.current[nextTab]?.focus();
                  }
                }}
                className={cn(
                  "relative inline-flex shrink-0 items-center gap-1.5 rounded-t-[6px] px-3 py-2 text-[12.5px] font-medium transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                  active
                    ? "text-foreground"
                    : "text-muted-foreground hover:text-foreground",
                )}
              >
                <Icon className="h-3.5 w-3.5" />
                <span>{tab.label}</span>
                {tab.badge && (
                  <span className="rounded-full bg-muted px-1.5 py-[1px] font-mono text-[10px] text-muted-foreground">
                    {tab.badge}
                  </span>
                )}
                {tab.dot && (
                  <span
                    className={cn(
                      "h-1.5 w-1.5 rounded-full",
                      tab.dot === "danger" ? "bg-red-500" : "bg-amber-500",
                    )}
                  />
                )}
                {active && (
                  <span className="absolute inset-x-1 bottom-0 h-[2px] rounded-full bg-foreground" />
                )}
              </button>
            );
          })}
        </div>

        {/* Tab Panel Content */}
        {detailTab === "identity" && (
          <div
            id="profile-tabpanel-identity"
            role="tabpanel"
            aria-labelledby="profile-tab-identity"
            className="space-y-4"
          >
            {/* Git Identity Parameters — clean single-surface hairline grid (no box-in-box) */}
            <Card className="overflow-hidden">
              <div className="flex items-center justify-between gap-2 border-b border-border/75 bg-muted/25 px-4 py-2.5">
                <h3 className="text-[12.5px] font-semibold text-foreground">
                  {zh ? "Git 提交身份与策略" : "Git Identity & Routing"}
                </h3>
                <Button
                  variant="ghost"
                  size="xs"
                  disabled={mutateDisabled}
                  title={mutateTip}
                  onClick={() => onEditProfile(p)}
                >
                  <Pencil className="h-3 w-3" />
                  {zh ? "修改参数" : "Edit"}
                </Button>
              </div>

              <div className="divide-y divide-border/65">
                <div className="grid sm:grid-cols-2 sm:divide-x divide-border/65">
                  <KeyValueCell label="Git user.name" value={p.gitUserName || "—"} />
                  <KeyValueCell
                    label="Git user.email"
                    value={p.gitUserEmail || "—"}
                    mono
                    className="border-t sm:border-t-0 border-border/65"
                  />
                </div>
                <div className="grid sm:grid-cols-2 sm:divide-x divide-border/65">
                  <KeyValueCell
                    label={zh ? "托管身份文件" : "Managed Identity File"}
                    value={`~/.gitconfig.d/${p.id}`}
                    mono
                  />
                  <KeyValueCell
                    label={zh ? "SSH 路由策略" : "SSH Route Strategy"}
                    value={
                      p.routeStrategy === "ssh_command"
                        ? t.profiles.strategyCommand
                        : t.profiles.strategyAlias
                    }
                    className="border-t sm:border-t-0 border-border/65"
                  />
                </div>
                <div className="grid sm:grid-cols-2 sm:divide-x divide-border/65">
                  <KeyValueCell
                    label={zh ? "SSH 提交签名" : "SSH Commit Signing"}
                    value={
                      p.signCommits ? (
                        <span className="inline-flex items-center gap-1.5 text-emerald-700 dark:text-emerald-300">
                          <CheckCircle2 className="h-3.5 w-3.5" />
                          {zh ? "已启用" : "Enabled"}
                        </span>
                      ) : (
                        <span className="font-normal text-muted-foreground">
                          {zh ? "未启用" : "Disabled"}
                        </span>
                      )
                    }
                    sub={p.signCommits && p.signingKeyPath ? p.signingKeyPath : undefined}
                  />
                  <KeyValueCell
                    label={p.notes ? (zh ? "备注" : "Notes") : zh ? "匹配规则" : "Active Rules"}
                    value={
                      p.notes ? (
                        p.notes
                      ) : activeRules.length > 0 ? (
                        <button
                          type="button"
                          onClick={() => setDetailTab("matching")}
                          className="inline-flex items-center gap-1 text-foreground hover:underline underline-offset-2 cursor-pointer"
                        >
                          <span>
                            {zh ? `${activeRules.length} 条规则已生效` : `${activeRules.length} active`}
                          </span>
                          <ArrowRight className="h-3 w-3 text-muted-foreground" />
                        </button>
                      ) : (
                        <span className="font-normal text-muted-foreground">
                          {zh ? "未配置" : "None"}
                        </span>
                      )
                    }
                    className="border-t sm:border-t-0 border-border/65"
                  />
                </div>
              </div>
            </Card>

            {/* Associated SSH Keys — clean flat list inside single card */}
            <Card className="overflow-hidden">
              <div className="flex items-center justify-between gap-2 border-b border-border/75 bg-muted/25 px-4 py-2.5">
                <h3 className="text-[12.5px] font-semibold text-foreground">
                  {zh ? "关联 SSH 密钥" : "Linked SSH Keys"}
                </h3>
                {primaryKeyMeta && (
                  <Button
                    variant="ghost"
                    size="xs"
                    onClick={() => navigateToKey(primaryKeyMeta.id)}
                  >
                    {zh ? "在密钥页管理" : "Manage in Keys"}
                    <ArrowRight className="h-3 w-3" />
                  </Button>
                )}
              </div>

              {profileKeys.length === 0 ? (
                <div className="px-4 py-6 text-center text-[12px] text-muted-foreground">
                  {zh
                    ? "该账号尚未绑定 SSH 密钥，点击「编辑」即可选择或新建密钥"
                    : "No SSH key bound yet. Click Edit to select or generate one."}
                </div>
              ) : (
                <div className="divide-y divide-border/65">
                  {profileKeys.map((item) => {
                    const km = item.meta;
                    return (
                      <div key={item.id} className="px-4 py-3.5 space-y-2">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <div className="flex flex-wrap items-center gap-2 min-w-0">
                            <KeyRound className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                            <span className="font-mono text-[13px] font-semibold text-foreground break-words">
                              {km?.filename || item.keyPath}
                            </span>
                            {km && (
                              <Badge variant="outline" className="font-mono uppercase">
                                {km.algorithm}
                                {km.bits ? ` · ${km.bits}` : ""}
                              </Badge>
                            )}
                            {km?.hasPrivateKey && (
                              <Badge variant={km.permissionOk ? "success" : "destructive"}>
                                {km.permissionOk
                                  ? `${km.permissionMode} ${zh ? "安全" : "OK"}`
                                  : `${km.permissionMode} ${zh ? "权限过宽" : "Too Open"}`}
                              </Badge>
                            )}
                            {km?.inSshAgent && (
                              <Badge variant="info">{t.keys.agentLoaded}</Badge>
                            )}
                            {km?.hasPassphrase === true && (
                              <Badge variant="outline">
                                <Lock className="h-3 w-3" />
                                {t.keys.passYes}
                              </Badge>
                            )}
                          </div>
                          <div className="flex items-center gap-1.5 shrink-0">
                            {km?.hasPrivateKey && !km.permissionOk && (
                              <Button
                                variant="subtle"
                                size="xs"
                                disabled={mutateDisabled || fixingKeyId === km.id}
                                onClick={() => void handleFixKeyPerm(km)}
                              >
                                <Wrench className="h-3 w-3" />
                                {fixingKeyId === km.id ? "..." : t.keys.fixPerm}
                              </Button>
                            )}
                            {km && profileKeys.length > 1 && (
                              <Button
                                variant="ghost"
                                size="xs"
                                onClick={() => navigateToKey(km.id)}
                              >
                                {zh ? "查看" : "Open"}
                                <ArrowRight className="h-3 w-3" />
                              </Button>
                            )}
                          </div>
                        </div>

                        <div className="space-y-1 text-[11.5px] pl-[22px]">
                          <div className="flex items-baseline gap-2 min-w-0">
                            <span className="w-10 shrink-0 text-muted-foreground">
                              {zh ? "路径" : "Path"}
                            </span>
                            <span className="font-mono text-foreground/90 break-words">
                              {item.keyPath || "—"}
                            </span>
                          </div>
                          {km?.fingerprintSha256 && (
                            <div className="flex items-baseline gap-2 min-w-0">
                              <span className="w-10 shrink-0 text-muted-foreground">
                                {zh ? "指纹" : "SHA"}
                              </span>
                              <span
                                className="font-mono text-[11px] text-muted-foreground break-all select-all"
                                title={km.fingerprintSha256}
                              >
                                {km.fingerprintSha256}
                              </span>
                            </div>
                          )}
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
            </Card>
          </div>
        )}

        {detailTab === "hosts" && (
          <div
            id="profile-tabpanel-hosts"
            role="tabpanel"
            aria-labelledby="profile-tab-hosts"
            className="space-y-3"
          >
            {p.endpoints.length === 0 ? (
              <Card className="px-5 py-10 text-center space-y-2">
                <p className="text-[12.5px] text-muted-foreground">
                  {zh ? "该账号尚未配置任何 SSH 连接端点" : "No SSH endpoints configured yet."}
                </p>
                <Button
                  variant="outline"
                  size="xs"
                  disabled={mutateDisabled}
                  onClick={() => onEditProfile(p)}
                >
                  <Pencil className="h-3 w-3" />
                  {zh ? "去编辑添加端点" : "Edit to Add Endpoint"}
                </Button>
              </Card>
            ) : (
              p.endpoints.map((ep) => {
                const epSynced = isEndpointSynced(committed.profiles, p, ep);
                const epTest = lastTests[ep.id];
                const epBusy = testingAll || Boolean(testingEndpoints[ep.id]);
                const epTarget = ep.isDefaultHost ? ep.hostname : ep.aliases[0] || ep.hostname;
                const cleanAliases = ep.aliases
                  .map((a) => a.trim())
                  .filter((a) => a && a.toLowerCase() !== ep.hostname.trim().toLowerCase());
                const sshCmdOnly = p.enabled && isSshCommandOnlyEndpoint(p, ep);

                return (
                  <Card key={ep.id} className="overflow-hidden">
                    <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border/75 bg-muted/25 px-4 py-2.5">
                      <div className="flex flex-wrap items-center gap-2 min-w-0 flex-1">
                        <PlatformBadge platform={ep.platform} />
                        <span
                          className="font-mono text-[13px] font-semibold text-foreground min-w-0 truncate"
                          title={`${ep.hostname}${ep.port !== 22 ? `:${ep.port}` : ""}`}
                        >
                          {ep.hostname}
                          {ep.port !== 22 ? `:${ep.port}` : ""}
                        </span>
                        {ep.isDefaultHost && (
                          <Badge variant="info">{t.profiles.defaultHostBadge}</Badge>
                        )}
                        {!epSynced && (
                          <Badge variant="warning">{zh ? "待应用" : "Pending"}</Badge>
                        )}
                        {epTest && (
                          <button
                            type="button"
                            onClick={() => inspectEndpointTest(p.id, ep.id, epTarget)}
                            className="cursor-pointer"
                            title={zh ? "点击在底部终端查看详情" : "View in test terminal"}
                          >
                            <Badge variant={epTest.success ? "success" : "destructive"}>
                              {epTest.success
                                ? `${epTest.latencyMs}ms`
                                : t.dashboard.failed}
                            </Badge>
                          </button>
                        )}
                      </div>
                      <Button
                        variant="outline"
                        size="xs"
                        disabled={epBusy || !p.enabled || !epSynced || !epTarget}
                        title={
                          !p.enabled
                            ? zh
                              ? "账号已停用，启用后可测试连接"
                              : "Enable profile to test connection"
                            : !epSynced
                              ? uncommittedTestTip
                              : undefined
                        }
                        onClick={() => void testEndpoint(p.id, ep.id, epTarget)}
                      >
                        <Play className="h-3 w-3" />
                        {epBusy ? "..." : zh ? "测试此端点" : "Test"}
                      </Button>
                    </div>

                    <div className="divide-y divide-border/65">
                      <div className="grid sm:grid-cols-2 sm:divide-x divide-border/65">
                        <KeyValueCell
                          label={zh ? "Host 别名 (Alias)" : "Host Aliases"}
                          value={
                            cleanAliases.length > 0 ? (
                              <AliasChipList
                                aliases={cleanAliases}
                                maxVisible={4}
                                mode="inline"
                                chipClassName="rounded-[5px] bg-muted/75 py-[1px] text-[11px] text-foreground"
                              />
                            ) : (
                              <span className="font-normal text-muted-foreground">
                                {ep.isDefaultHost
                                  ? zh
                                    ? "直接使用默认主机"
                                    : "Default hostname"
                                  : "—"}
                              </span>
                            )
                          }
                        />
                        <KeyValueCell
                          label="HostName / Port"
                          value={`${ep.hostname || "—"} : ${ep.port || 22}`}
                          mono
                          className="border-t sm:border-t-0 border-border/65"
                        />
                      </div>
                      <div className="grid sm:grid-cols-2 sm:divide-x divide-border/65">
                        <KeyValueCell
                          label={zh ? "登录用户 (User)" : "SSH User"}
                          value={ep.user || "git"}
                          mono
                        />
                        <KeyValueCell
                          label={zh ? "私钥路径 (IdentityFile)" : "IdentityFile"}
                          value={ep.keyPath || ep.keyId || "—"}
                          mono
                          className="border-t sm:border-t-0 border-border/65"
                        />
                      </div>
                      <div className="grid sm:grid-cols-2 sm:divide-x divide-border/65">
                        <KeyValueCell
                          label={zh ? "防串号与 Agent 选项" : "Isolation & Agent"}
                          value={`IdentitiesOnly: ${ep.identitiesOnly ? "yes" : "no"}`}
                          sub={[
                            health?.os === "macos" && ep.useKeychain ? "UseKeychain: yes" : null,
                            ep.addKeysToAgent ? "AddKeysToAgent: yes" : null,
                          ]
                            .filter(Boolean)
                            .join(" · ") || undefined}
                          mono
                        />
                        <KeyValueCell
                          label={zh ? "代理 / 跳板机" : "Proxy / Jump"}
                          value={
                            ep.proxyJump || ep.proxyCommand || (
                              <span className="font-normal text-muted-foreground">
                                {zh ? "直连（无代理）" : "Direct"}
                              </span>
                            )
                          }
                          mono={Boolean(ep.proxyJump || ep.proxyCommand)}
                          className="border-t sm:border-t-0 border-border/65"
                        />
                      </div>
                    </div>

                    <div className="border-t border-border/75 bg-muted/20 px-4 py-3 space-y-1.5">
                      <div className="flex items-center gap-1.5 text-[11px] font-medium text-muted-foreground">
                        <FileCode2 className="h-3 w-3" />
                        <span>
                          {sshCmdOnly
                            ? zh
                              ? `~/.gitconfig.d/${p.id} 路由片段`
                              : `~/.gitconfig.d/${p.id} Snippet`
                            : zh
                              ? "~/.ssh/config 生成片段"
                              : "~/.ssh/config Snippet"}
                        </span>
                      </div>
                      <pre className="overflow-x-auto rounded-[7px] border border-border/70 bg-card px-3 py-2 font-mono text-[11px] leading-relaxed text-foreground/90 select-all">
                        {buildSshConfigPreview(p, ep, health?.os, zh)}
                      </pre>
                    </div>
                  </Card>
                );
              })
            )}
          </div>
        )}

        {detailTab === "matching" && (
          <Card
            id="profile-tabpanel-matching"
            role="tabpanel"
            aria-labelledby="profile-tab-matching"
            className="p-4 space-y-4"
          >
            <div className="flex flex-wrap items-start justify-between gap-3">
              <div>
                <h3 className="text-[13.5px] font-semibold text-foreground">
                  {zh
                    ? "仓库自动匹配规则 (Git includeIf)"
                    : "Auto-Match Rules (Git includeIf)"}
                </h3>
                <p className="mt-0.5 text-[11.5px] text-muted-foreground">
                  {zh
                    ? `当仓库命中以下本地目录或远程 URL 规则时，自动应用 ${p.gitUserName} 与对应 SSH 密钥`
                    : `Automatically applies ${p.gitUserName} and its SSH key when matching local directories or remote URLs`}
                </p>
              </div>
              <Button
                variant="outline"
                size="sm"
                disabled={mutateDisabled || applying}
                title={mutateTip}
                onClick={() => void handleQuickAddDirectory(p)}
              >
                <FolderPlus className="h-3.5 w-3.5" />
                {zh ? "添加本地目录" : "Add Directory"}
              </Button>
            </div>

            {totalGitdirCount === 0 && remoteRules.length === 0 ? (
              <div className="rounded-[9px] border border-dashed border-border px-4 py-6 text-center text-[12px] text-muted-foreground">
                {zh
                  ? "暂未配置目录或远程仓库匹配规则；点击右上角「添加本地目录」，即可让该文件夹下的所有仓库自动使用此账号。"
                  : "No directory or remote URL rules configured yet. Click Add Directory to bind a local workspace folder."}
              </div>
            ) : totalGitdirCount > 0 ? (
              <div className="space-y-2">
                {remoteRules.length > 0 && (
                  <div className="text-[11.5px] font-medium text-muted-foreground">
                    {zh
                      ? `本地目录自动匹配规则（${totalGitdirCount} 条 · gitdir/i:）`
                      : `Local Directory Rules (${totalGitdirCount} · gitdir/i:)`}
                  </div>
                )}
                {gitdirItems.map((item) => (
                  <div
                    key={`${item.scopeId}-${item.value}`}
                    className="group flex items-center justify-between gap-3 rounded-[9px] border border-border/80 bg-muted/20 px-3.5 py-2.5"
                  >
                    <div className="flex items-start gap-2.5 min-w-0 flex-1">
                      <FolderGit2 className="mt-0.5 h-4 w-4 shrink-0 text-muted-foreground" />
                      <div className="min-w-0 flex-1">
                        <div className="font-mono text-[12.5px] font-medium text-foreground break-words">
                          {item.value}
                        </div>
                        <div className="mt-0.5 text-[11px] text-muted-foreground truncate">
                          {zh
                            ? `自动应用 ${p.gitUserName}${primaryKeyMeta ? ` 与 ${primaryKeyMeta.filename}` : ""}`
                            : `Auto-applies ${p.gitUserName}${primaryKeyMeta ? ` & ${primaryKeyMeta.filename}` : ""}`}
                        </div>
                      </div>
                    </div>
                    <div className="flex shrink-0 items-center gap-1.5">
                      <Badge variant={item.enabled ? "success" : "outline"}>
                        {item.enabled
                          ? zh
                            ? "已生效"
                            : "Active"
                          : zh
                            ? "已停用"
                            : "Inactive"}
                      </Badge>
                      {!mutateDisabled && (
                        <Button
                          variant="ghost"
                          size="icon-sm"
                          className="text-muted-foreground/70 opacity-45 group-hover:opacity-100 group-focus-within:opacity-100 focus-visible:opacity-100 hover:text-red-500 transition-opacity"
                          title={zh ? "移除此目录规则" : "Remove directory rule"}
                          aria-label={zh ? "移除此目录规则" : "Remove directory rule"}
                          onClick={() =>
                            setPendingRemoveRule({
                              kind: "dir",
                              profile: p,
                              scopeId: item.scopeId,
                              dir: item.value,
                            })
                          }
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </Button>
                      )}
                    </div>
                  </div>
                ))}
                {customGitdirRules.map((rule) => (
                  <div
                    key={`custom-${rule.id}`}
                    className="group flex items-center justify-between gap-3 rounded-[9px] border border-border/80 bg-muted/20 px-3.5 py-2.5"
                  >
                    <div className="flex items-start gap-2.5 min-w-0 flex-1">
                      <FolderGit2 className="mt-0.5 h-4 w-4 shrink-0 text-muted-foreground" />
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-1.5">
                          <span className="font-mono text-[12.5px] font-medium text-foreground break-words">
                            {rule.pattern}
                          </span>
                          <Badge variant="outline">{t.rules.customTag}</Badge>
                        </div>
                        <div className="mt-0.5 text-[11px] text-muted-foreground truncate">
                          {zh
                            ? `自定义目录规则 · 自动应用 ${p.gitUserName}${primaryKeyMeta ? ` 与 ${primaryKeyMeta.filename}` : ""}`
                            : `Custom directory rule · Auto-applies ${p.gitUserName}${primaryKeyMeta ? ` & ${primaryKeyMeta.filename}` : ""}`}
                        </div>
                      </div>
                    </div>
                    <div className="flex shrink-0 items-center gap-1.5">
                      <Badge variant={rule.enabled && p.enabled ? "success" : "outline"}>
                        {rule.enabled && p.enabled
                          ? zh
                            ? "已生效"
                            : "Active"
                          : zh
                            ? "已停用"
                            : "Inactive"}
                      </Badge>
                      {!mutateDisabled && (
                        <Button
                          variant="ghost"
                          size="icon-sm"
                          className="text-muted-foreground/70 opacity-45 group-hover:opacity-100 group-focus-within:opacity-100 focus-visible:opacity-100 hover:text-red-500 transition-opacity"
                          title={zh ? "移除此自定义目录规则" : "Remove custom directory rule"}
                          aria-label={zh ? "移除此自定义目录规则" : "Remove custom directory rule"}
                          onClick={() =>
                            setPendingRemoveRule({
                              kind: "custom",
                              profile: p,
                              ruleId: rule.id,
                              pattern: rule.pattern,
                            })
                          }
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </Button>
                      )}
                    </div>
                  </div>
                ))}
              </div>
            ) : null}

            {remoteRules.length > 0 && (
              <div
                className={cn(
                  "space-y-2",
                  totalGitdirCount > 0 && "pt-2 border-t border-border/70",
                )}
              >
                <div className="text-[11.5px] font-medium text-muted-foreground">
                  {zh
                    ? `远程仓库 URL 自动匹配规则（${remoteRules.length} 条 · Git ≥ 2.36）`
                    : `Remote URL Auto-Match Rules (${remoteRules.length} · Git ≥ 2.36)`}
                </div>
                <div className="space-y-1.5">
                  {remoteRules.map((rule) => (
                    <div
                      key={rule.id}
                      className="flex items-center justify-between gap-2 rounded-[8px] border border-border/70 bg-muted/15 px-3 py-2"
                    >
                      <div className="flex items-center gap-2 min-w-0">
                        <Globe className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                        <span className="font-mono text-[11.5px] text-foreground/90 truncate" title={rule.pattern}>
                          {rule.pattern}
                        </span>
                      </div>
                      <Badge variant={rule.enabled && p.enabled ? "success" : "outline"}>
                        {rule.enabled && p.enabled
                          ? zh
                            ? "已生效"
                            : "Active"
                          : zh
                            ? "已停用"
                            : "Inactive"}
                      </Badge>
                    </div>
                  ))}
                </div>
              </div>
            )}

            <div className="flex flex-wrap items-center justify-between gap-2 pt-2 border-t border-border/70 text-[11.5px]">
              <button
                type="button"
                onClick={() => setPage("rules")}
                className="inline-flex items-center gap-1 font-medium text-muted-foreground hover:text-foreground transition-colors cursor-pointer"
              >
                <span>{zh ? "前往全局路由规则排序与测试" : "Open Global Routing Rules & Tester"}</span>
                <ArrowRight className="h-3 w-3" />
              </button>
              {scanResult && repoCount > 0 && (
                <button
                  type="button"
                  onClick={() => navigateToRepos({ profileId: p.id })}
                  className="inline-flex items-center gap-1 font-medium text-muted-foreground hover:text-foreground transition-colors cursor-pointer"
                >
                  <span>
                    {zh ? `查看命中的 ${repoCount} 个本地仓库` : `View ${repoCount} matched repo(s)`}
                  </span>
                  <ArrowRight className="h-3 w-3" />
                </button>
              )}
            </div>
          </Card>
        )}

        {detailTab === "diagnostics" && (
          <Card
            id="profile-tabpanel-diagnostics"
            role="tabpanel"
            aria-labelledby="profile-tab-diagnostics"
            className="p-4 space-y-4"
          >
            <div className="flex flex-wrap items-start justify-between gap-3">
              <div>
                <h3 className="text-[13.5px] font-semibold text-foreground">
                  {zh ? "SSH 握手与权限排查清单" : "SSH Handshake & Permission Checklist"}
                </h3>
                <p className="mt-0.5 text-[11.5px] text-muted-foreground">
                  {zh
                    ? "逐项验证本地私钥权限、Agent 加载状态、配置同步与远程 Git 服务认证状态"
                    : "Verifies private key permissions, ssh-agent state, local config sync, and remote authentication"}
                </p>
              </div>
              <div className="flex items-center gap-2">
                {debugEndpointTarget && debugEndpointTarget.target && (
                  <Button
                    variant="outline"
                    size="xs"
                    disabled={anyTesting || !p.enabled || !allEndpointsSynced}
                    title={
                      !p.enabled
                        ? zh
                          ? "账号已停用，启用后可测试连接"
                          : "Enable profile to test connection"
                        : !allEndpointsSynced
                          ? uncommittedTestTip
                          : undefined
                    }
                    onClick={() =>
                      void testEndpoint(
                        p.id,
                        debugEndpointTarget.ep.id,
                        debugEndpointTarget.target,
                        { verbose: true },
                      )
                    }
                  >
                    <Wrench className="h-3 w-3" />
                    {zh ? "-v 详细诊断" : "-v Debug"}
                  </Button>
                )}
                <Button
                  size="xs"
                  disabled={
                    anyTesting ||
                    !p.enabled ||
                    p.endpoints.length === 0 ||
                    !allEndpointsSynced
                  }
                  title={
                    !p.enabled
                      ? zh
                        ? "账号已停用，启用后可测试连接"
                        : "Enable profile to test connection"
                      : p.endpoints.length === 0
                        ? zh
                          ? "尚未配置 SSH 连接"
                          : "No SSH endpoint configured"
                        : !allEndpointsSynced
                          ? uncommittedTestTip
                          : undefined
                  }
                  onClick={() => onRunProfileTest(p)}
                >
                  <Play className="h-3 w-3" />
                  {anyTesting
                    ? zh
                      ? "检测中..."
                      : "Running..."
                    : zh
                      ? "重新运行检测"
                      : "Run Check"}
                </Button>
              </div>
            </div>

            {/* 2x2 Diagnostic Cards */}
            <div className="grid gap-3 xl:grid-cols-2">
              {/* 1. Private Key Permissions */}
              <div className="flex items-start justify-between gap-3 rounded-[10px] border border-border/85 bg-muted/20 p-3.5">
                <div className="flex items-start gap-2.5 min-w-0">
                  {keyPermBad ? (
                    <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-red-500" />
                  ) : keyMissingOrPubOnly ? (
                    <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-500" />
                  ) : (
                    <CheckCircle2
                      className={cn(
                        "mt-0.5 h-4 w-4 shrink-0",
                        keyPermOk ? "text-emerald-600 dark:text-emerald-400" : "text-muted-foreground",
                      )}
                    />
                  )}
                  <div className="min-w-0">
                    <div className="text-[12.5px] font-semibold text-foreground">
                      {zh ? "私钥文件权限检查" : "Private Key Permissions"}
                    </div>
                    <div className="mt-0.5 text-[11.5px] text-muted-foreground break-words">
                      {keyPermBad?.meta
                        ? health?.os === "windows"
                          ? zh
                            ? `${keyPermBad.meta.filename} ACL 权限过宽（${keyPermBad.meta.permissionMode}），建议修复为仅当前用户可读写`
                            : `${keyPermBad.meta.filename} ACL is too open (${keyPermBad.meta.permissionMode}); restrict to owner`
                          : zh
                            ? `${keyPermBad.meta.filename} 权限过宽（${keyPermBad.meta.permissionMode}），需修复为 0600`
                            : `${keyPermBad.meta.filename} is too open (${keyPermBad.meta.permissionMode}), expected 0600`
                        : keyMissingOrPubOnly
                          ? keyMissingOrPubOnly.meta
                            ? zh
                              ? `${keyMissingOrPubOnly.meta.filename} 仅存在 .pub 公钥，缺少本地私钥文件`
                              : `${keyMissingOrPubOnly.meta.filename} is public-key only (private key missing)`
                            : zh
                              ? `未在本地找到私钥文件：${keyMissingOrPubOnly.keyPath}`
                              : `Private key file not found: ${keyMissingOrPubOnly.keyPath}`
                          : keyPermOk && okKeyMeta
                            ? health?.os === "windows"
                              ? zh
                                ? `ACL 权限安全（${okKeyMeta.permissionMode}）`
                                : `ACL permissions secure (${okKeyMeta.permissionMode})`
                              : zh
                                ? `chmod ${okKeyMeta.permissionMode} / 仅当前用户可读写`
                                : `Mode ${okKeyMeta.permissionMode} / owner-only`
                            : zh
                              ? "尚未绑定本地私钥文件"
                              : "No local private key linked"}
                    </div>
                  </div>
                </div>
                <div className="shrink-0">
                  {keyPermBad?.meta ? (
                    <Button
                      variant="subtle"
                      size="xs"
                      disabled={mutateDisabled || fixingKeyId === keyPermBad.meta.id}
                      onClick={() => void handleFixKeyPerm(keyPermBad.meta!)}
                    >
                      {fixingKeyId === keyPermBad.meta.id ? "..." : zh ? "修复" : "Fix"}
                    </Button>
                  ) : keyMissingOrPubOnly ? (
                    <Badge variant="warning">{zh ? "缺失" : "Missing"}</Badge>
                  ) : (
                    <Badge variant={keyPermOk ? "success" : "outline"}>
                      {keyPermOk ? (zh ? "通过" : "Pass") : zh ? "未绑定" : "None"}
                    </Badge>
                  )}
                </div>
              </div>

              {/* 2. SSH Agent Loading */}
              <div className="flex items-start justify-between gap-3 rounded-[10px] border border-border/85 bg-muted/20 p-3.5">
                <div className="flex items-start gap-2.5 min-w-0">
                  <ShieldCheck
                    className={cn(
                      "mt-0.5 h-4 w-4 shrink-0",
                      anyAgentLoaded
                        ? "text-emerald-600 dark:text-emerald-400"
                        : "text-muted-foreground",
                    )}
                  />
                  <div className="min-w-0">
                    <div className="text-[12.5px] font-semibold text-foreground">
                      {zh ? "SSH Agent 密钥加载" : "SSH Agent Key Cache"}
                    </div>
                    <div className="mt-0.5 text-[11.5px] text-muted-foreground break-words">
                      {anyAgentLoaded
                        ? zh
                          ? "已驻留本机 ssh-agent 内存缓存"
                          : "Loaded in local ssh-agent memory"
                        : primaryKeyMeta?.hasPassphrase
                          ? zh
                            ? "加密私钥尚未加入 ssh-agent，建议先用 ssh-add 加载"
                            : "Passphrase key not in ssh-agent; run ssh-add to unlock"
                          : zh
                            ? "未加载到 Agent（无密码私钥可通过 IdentityFile 直连）"
                            : "Not cached in agent (unencrypted key connects directly via IdentityFile)"}
                    </div>
                  </div>
                </div>
                <Badge variant={anyAgentLoaded ? "success" : "outline"} className="shrink-0">
                  {anyAgentLoaded ? (zh ? "已加载" : "Loaded") : zh ? "直连" : "Direct"}
                </Badge>
              </div>

              {/* 3. Local Config Sync & Conflicts */}
              <div className="flex items-start justify-between gap-3 rounded-[10px] border border-border/85 bg-muted/20 p-3.5">
                <div className="flex items-start gap-2.5 min-w-0">
                  {configClean ? (
                    <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-emerald-600 dark:text-emerald-400" />
                  ) : !p.enabled && allEndpointsSynced && pIssues.length === 0 ? (
                    <Activity className="mt-0.5 h-4 w-4 shrink-0 text-muted-foreground" />
                  ) : (
                    <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-500" />
                  )}
                  <div className="min-w-0">
                    <div className="text-[12.5px] font-semibold text-foreground">
                      {zh ? "本地配置同步与冲突" : "Config Sync & Conflicts"}
                    </div>
                    <div className="mt-0.5 text-[11.5px] text-muted-foreground break-words">
                      {!p.enabled
                        ? allEndpointsSynced
                          ? zh
                            ? "账号当前处于停用状态，未写入激活规则"
                            : "Profile is currently disabled"
                          : zh
                            ? "账号停用变更尚未落盘，请先应用草稿"
                            : "Disabled state is staged in draft; apply changes to sync"
                        : pIssues.length > 0
                          ? zh
                            ? pIssues[0].messageZh
                            : pIssues[0].messageEn
                          : !allEndpointsSynced
                            ? zh
                              ? "有草稿变更尚未写入 ~/.ssh/config，请先应用变更"
                              : "Pending draft changes have not been written to ~/.ssh/config yet"
                            : zh
                              ? `~/.ssh/config 与 ~/.gitconfig.d/${p.id} 已同步且无冲突`
                              : `~/.ssh/config & ~/.gitconfig.d/${p.id} synced with zero conflicts`}
                    </div>
                  </div>
                </div>
                <Badge
                  variant={
                    configClean
                      ? "success"
                      : pIssues.some((i) => i.severity === "error")
                        ? "destructive"
                        : pIssues.length > 0 || !allEndpointsSynced
                          ? "warning"
                          : "outline"
                  }
                  className="shrink-0"
                >
                  {configClean
                    ? zh
                      ? "通过"
                      : "Pass"
                    : pIssues.length > 0
                      ? zh
                        ? "冲突"
                        : "Conflict"
                      : !allEndpointsSynced
                        ? zh
                          ? "待应用"
                          : "Pending"
                        : zh
                          ? "已停用"
                          : "Disabled"}
                </Badge>
              </div>

              {/* 4. Remote Git SSH Public Key Auth */}
              <div
                role={spotlightEndpointTest?.res ? "button" : undefined}
                tabIndex={spotlightEndpointTest?.res ? 0 : undefined}
                onClick={() => {
                  if (spotlightEndpointTest?.res) {
                    inspectEndpointTest(
                      p.id,
                      spotlightEndpointTest.ep.id,
                      spotlightEndpointTest.target,
                    );
                  }
                }}
                onKeyDown={(ev) => {
                  if (!spotlightEndpointTest?.res) return;
                  if (ev.key === "Enter" || ev.key === " ") {
                    ev.preventDefault();
                    inspectEndpointTest(
                      p.id,
                      spotlightEndpointTest.ep.id,
                      spotlightEndpointTest.target,
                    );
                  }
                }}
                className={cn(
                  "flex items-start justify-between gap-3 rounded-[10px] border border-border/85 bg-muted/20 p-3.5 transition-colors",
                  spotlightEndpointTest?.res &&
                    "hover:border-foreground/30 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                )}
                title={
                  spotlightEndpointTest?.res
                    ? zh
                      ? "点击在底部实时测试终端查看完整回显"
                      : "Click to view full output in test terminal"
                    : undefined
                }
              >
                <div className="flex items-start gap-2.5 min-w-0">
                  {failedEndpointTest ? (
                    <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-red-500" />
                  ) : spotlightEndpointTest?.res?.success ? (
                    <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-emerald-600 dark:text-emerald-400" />
                  ) : (
                    <Activity className="mt-0.5 h-4 w-4 shrink-0 text-muted-foreground" />
                  )}
                  <div className="min-w-0">
                    <div className="text-[12.5px] font-semibold text-foreground">
                      {zh ? "远程 Git 公钥认证" : "Remote SSH Key Auth"}
                    </div>
                    <div className="mt-0.5 text-[11.5px] text-muted-foreground break-words">
                      {spotlightEndpointTest?.res ? (
                        <>
                          {p.endpoints.length > 1 && (
                            <span className="mr-1 font-mono text-foreground/85">
                              [{spotlightEndpointTest.target}]
                            </span>
                          )}
                          <span>{spotlightEndpointTest.res.summary}</span>
                          <span className="ml-1.5 font-mono text-[10.5px] opacity-80">
                            · {spotlightEndpointTest.res.latencyMs}ms ·{" "}
                            {formatRelativeTime(spotlightEndpointTest.res.testedAt, zh)}
                          </span>
                        </>
                      ) : zh ? (
                        "尚未运行远程连接测试，点击右上角「重新运行检测」验证"
                      ) : (
                        "Not tested yet. Click Run Check to verify remote auth."
                      )}
                    </div>
                  </div>
                </div>
                <Badge
                  variant={
                    failedEndpointTest
                      ? "destructive"
                      : spotlightEndpointTest?.res?.success
                        ? "success"
                        : "outline"
                  }
                  className="shrink-0"
                >
                  {failedEndpointTest
                    ? zh
                      ? "失败"
                      : "Failed"
                    : spotlightEndpointTest?.res?.success
                      ? p.endpoints.length > 1
                        ? `${passedEndpointCount}/${p.endpoints.length}`
                        : zh
                          ? "通过"
                          : "Pass"
                      : zh
                        ? "未测试"
                        : "Untested"}
                </Badge>
              </div>
            </div>
          </Card>
        )}
      </div>
    );
  };

  const railMaxHeight = !terminalOpen
    ? "calc(100vh - 124px)"
    : terminalCollapsed
      ? "calc(100vh - 162px)"
      : `max(220px, calc(100vh - ${terminalHeight + 174}px))`;

  return (
    <>
    <div className="flex items-start gap-5">
      {/* Left Selectable Profile Rail */}
      <aside
        style={{ maxHeight: railMaxHeight }}
        className="sticky top-0 flex w-[228px] lg:w-[252px] xl:w-[276px] shrink-0 min-h-0 flex-col space-y-2.5"
      >
        <div className="flex items-center justify-between px-0.5">
          <span className="text-[12px] font-semibold text-foreground/85">
            {zh ? "已配置账号" : "Configured Profiles"}
          </span>
          <span className="font-mono text-[11px] text-muted-foreground">
            {hasActiveFilter
              ? `${filteredProfiles.length} / ${allProfilesCount}`
              : zh
                ? `${allProfilesCount} 个账号`
                : `${allProfilesCount}`}
          </span>
        </div>

        {/* Integrated Compact Search */}
        <div className="relative">
          <Search className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 h-3.5 w-3.5 text-muted-foreground" />
          <Input
            className="h-8 pl-8 pr-7 text-[12px]"
            value={searchQuery}
            onChange={(e) => onSearchChange(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape" && searchQuery) {
                e.stopPropagation();
                onSearchChange("");
              }
            }}
            placeholder={zh ? "搜索账号、Host 别名或密钥..." : "Search profile, host, key..."}
          />
          {searchQuery && (
            <button
              type="button"
              aria-label={zh ? "清空搜索" : "Clear search"}
              onClick={() => onSearchChange("")}
              className="absolute right-1.5 top-1/2 -translate-y-1/2 rounded p-0.5 text-muted-foreground/70 hover:bg-muted hover:text-foreground cursor-pointer"
            >
              <X className="h-3 w-3" />
            </button>
          )}
        </div>

        {/* Compact Status / Platform filter row (shown when useful) */}
        {(allProfilesCount >= 4 || hasActiveFilter) && (
          <div className="flex items-center gap-1.5">
            <Select
              className="h-7 flex-1 text-[11px] py-0"
              value={statusFilter}
              onChange={(e) =>
                onStatusFilterChange(e.target.value as "all" | "enabled" | "disabled")
              }
            >
              <option value="all">{zh ? "全部状态" : "All status"}</option>
              <option value="enabled">{t.common.enabled}</option>
              <option value="disabled">{t.common.disabled}</option>
            </Select>
            {availablePlatforms.length >= 2 && (
              <Select
                className="h-7 flex-1 text-[11px] py-0"
                value={platformFilter}
                onChange={(e) =>
                  onPlatformFilterChange(e.target.value as "all" | PlatformKind)
                }
              >
                <option value="all">{zh ? "全部平台" : "All platforms"}</option>
                {availablePlatforms.map((pk) => (
                  <option key={pk} value={pk}>
                    {PLATFORM_PRESETS[pk].label}
                  </option>
                ))}
              </Select>
            )}
          </div>
        )}

        {/* Scrollable Profile List */}
        {filteredProfiles.length === 0 ? (
          <Card className="px-4 py-8 text-center space-y-2">
            <p className="text-[12px] text-muted-foreground">
              {zh ? "没有匹配的账号" : "No matching profiles"}
            </p>
            {hasActiveFilter && (
              <Button variant="outline" size="xs" onClick={onResetFilters}>
                {zh ? "清除筛选" : "Clear filters"}
              </Button>
            )}
          </Card>
        ) : (
          <div className="flex-1 overflow-y-auto space-y-2 pr-0.5 pb-1">
            {filteredProfiles.map((p) => {
              const selected = selectedProfile?.id === p.id;
              const primaryEp = p.endpoints[0];
              const primaryKeyMeta = primaryEp ? resolveKeyMeta(primaryEp) : undefined;
              const keyLabel = primaryKeyMeta?.filename || primaryEp?.keyId || "";
              const hostLabel = primaryEp
                ? primaryEp.isDefaultHost
                  ? primaryEp.hostname
                  : primaryEp.aliases[0] || primaryEp.hostname
                : "";
              const epTestResults = p.endpoints
                .map((ep) => lastTests[ep.id])
                .filter((r): r is NonNullable<typeof r> => Boolean(r));
              const anyFailedTest = epTestResults.find((r) => !r.success);
              const primaryTest = anyFailedTest ?? epTestResults[0];
              const anyTesting = testingAll || p.endpoints.some((e) => testingEndpoints[e.id]);

              return (
                <button
                  key={p.id}
                  type="button"
                  data-profile-id={p.id}
                  onClick={() => onSelect(p.id)}
                  className={cn(
                    "w-full rounded-[10px] border p-3 text-left transition-all cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                    selected
                      ? "border-foreground/35 bg-card shadow-xs ring-1 ring-foreground/[0.06]"
                      : "border-border/75 bg-card/55 hover:border-border hover:bg-card",
                    !p.enabled && "opacity-60",
                  )}
                >
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-2 min-w-0">
                      <span
                        className="h-2.5 w-2.5 shrink-0 rounded-full"
                        style={{ backgroundColor: p.color }}
                      />
                      <span className="truncate text-[13px] font-semibold text-foreground">
                        {p.name}
                      </span>
                    </div>
                    <span
                      className={cn(
                        "shrink-0 font-mono text-[10.5px] tabular-nums",
                        anyTesting
                          ? "text-sky-600 dark:text-sky-400"
                          : !p.enabled
                            ? "text-muted-foreground/60"
                            : primaryTest?.success
                              ? "text-emerald-600 dark:text-emerald-400"
                              : primaryTest
                                ? "text-red-600 dark:text-red-400"
                                : "text-muted-foreground/55",
                      )}
                    >
                      {anyTesting
                        ? "..."
                        : !p.enabled
                          ? zh
                            ? "停用"
                            : "Off"
                          : primaryTest?.success
                            ? `${primaryTest.latencyMs}ms`
                            : primaryTest
                              ? zh
                                ? "失败"
                                : "Fail"
                              : "--"}
                    </span>
                  </div>

                  <div className="mt-1 truncate text-[11.5px] text-muted-foreground">
                    {p.gitUserEmail}
                  </div>

                  {(keyLabel || hostLabel) && (
                    <div className="mt-2 flex flex-wrap items-center gap-1.5">
                      {keyLabel && (
                        <span className="max-w-full truncate rounded-[5px] bg-muted/85 px-1.5 py-[2px] font-mono text-[10.5px] text-foreground/85">
                          {keyLabel}
                        </span>
                      )}
                      {hostLabel && (
                        <span className="max-w-full truncate rounded-[5px] bg-muted/85 px-1.5 py-[2px] font-mono text-[10.5px] text-foreground/85">
                          {hostLabel}
                        </span>
                      )}
                    </div>
                  )}
                </button>
              );
            })}
          </div>
        )}
      </aside>

      {/* Right Detail Workspace */}
      {selectedProfile ? (
        renderDetail(selectedProfile)
      ) : (
        <Card className="flex-1 px-6 py-16 text-center text-[12.5px] text-muted-foreground">
          {zh ? "请在左侧选择一个账号查看详情" : "Select a profile on the left to inspect details"}
        </Card>
      )}
    </div>

    <Modal
      open={Boolean(pendingRemoveRule)}
      onClose={() => setPendingRemoveRule(null)}
      title={zh ? "移除目录匹配规则？" : "Remove directory rule?"}
      widthClass="max-w-sm"
      footer={
        <>
          <span />
          <div className="flex items-center gap-2">
            <Button
              variant="outline"
              size="sm"
              onClick={() => setPendingRemoveRule(null)}
            >
              {t.common.cancel}
            </Button>
            <Button
              variant="destructive"
              size="sm"
              disabled={applying}
              onClick={() => {
                const target = pendingRemoveRule;
                setPendingRemoveRule(null);
                if (!target) return;
                if (target.kind === "dir") {
                  void handleRemoveDirectory(target.profile, target.scopeId, target.dir);
                } else {
                  void handleRemoveCustomGitdirRule(
                    target.profile,
                    target.ruleId,
                    target.pattern,
                  );
                }
              }}
            >
              {zh ? "确认移除" : "Remove"}
            </Button>
          </div>
        </>
      }
    >
      {pendingRemoveRule && (
        <p className="text-[12.5px] leading-relaxed text-muted-foreground">
          {zh ? "确认从账号「" : "Remove directory rule "}
          <span className="font-medium text-foreground">
            {pendingRemoveRule.profile.name}
          </span>
          {zh ? "」移除目录规则 " : ": "}
          <code className="rounded bg-muted px-1.5 py-0.5 font-mono text-[11.5px] text-foreground break-all">
            {pendingRemoveRule.kind === "dir"
              ? pendingRemoveRule.dir
              : pendingRemoveRule.pattern}
          </code>
          {zh ? " 吗？" : "?"}
        </p>
      )}
    </Modal>
    </>
  );
}
