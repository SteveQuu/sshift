import { useEffect, useMemo, useState, type CSSProperties } from "react";
import {
  Activity,
  AlertTriangle,
  Copy,
  GitMerge,
  KeyRound,
  LayoutGrid,
  List,
  PanelLeft,
  Pencil,
  Plus,
  Search,
  Trash2,
  Users,
  X,
} from "lucide-react";
import { AliasChipList } from "@/components/OverflowList";
import { PlatformBadge } from "@/components/PlatformIcon";
import { Badge, Button, Card, Input, SegmentedControl, Select, Switch } from "@/components/ui";
import { ProfileWorkbench } from "@/features/profiles/ProfileWorkbench";
import { api } from "@/lib/ipc";
import {
  PLATFORM_PRESETS,
  cn,
  copyToClipboard,
  countMergeableEndpoints,
  countMergeableScopes,
  isEndpointSynced,
  matchSshKeyMeta,
  mergeCompatibleScopes,
  mergeDuplicateEndpoints,
  parseBackendError,
} from "@/lib/utils";
import { useAppStore, useI18n } from "@/stores/appStore";
import type { PlatformKind, Profile } from "@/types/models";

const FILTER_AUTO_THRESHOLD = 5;

export function ProfilesPage({
  onCreateProfile,
  onEditProfile,
}: {
  onCreateProfile: () => void;
  onEditProfile: (profile: Profile) => void;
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
  const applying = useAppStore((s) => s.applying);
  const commitOrStage = useAppStore((s) => s.commitOrStage);
  const testEndpoint = useAppStore((s) => s.testEndpoint);
  const testAllEndpoints = useAppStore((s) => s.testAllEndpoints);
  const inspectEndpointTest = useAppStore((s) => s.inspectEndpointTest);
  const setActiveTerminalTab = useAppStore((s) => s.setActiveTerminalTab);
  const addToast = useAppStore((s) => s.addToast);
  const setPage = useAppStore((s) => s.setPage);
  const scanResult = useAppStore((s) => s.scanResult);
  const navigateToRepos = useAppStore((s) => s.navigateToRepos);
  const navigateToKey = useAppStore((s) => s.navigateToKey);
  const refreshKeys = useAppStore((s) => s.refreshKeys);
  const pendingFocusProfileId = useAppStore((s) => s.pendingFocusProfileId);
  const consumePendingFocusProfile = useAppStore((s) => s.consumePendingFocusProfile);

  const [view, setView] = useState<"workbench" | "card" | "table">("workbench");
  const [isWideScreen, setIsWideScreen] = useState<boolean>(() =>
    typeof window !== "undefined" ? window.innerWidth >= 1040 : true,
  );
  const [selectedProfileId, setSelectedProfileId] = useState<string | null>(
    () => draft.profiles[0]?.id ?? null,
  );
  const [expandedEndpoints, setExpandedEndpoints] = useState<Record<string, boolean>>({});
  const [highlightProfileId, setHighlightProfileId] = useState<string | null>(null);
  const [filterOpen, setFilterOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [statusFilter, setStatusFilter] = useState<"all" | "enabled" | "disabled">("all");
  const [platformFilter, setPlatformFilter] = useState<"all" | PlatformKind>("all");

  useEffect(() => {
    if (typeof window === "undefined") return;
    const mq = window.matchMedia("(min-width: 1040px)");
    const sync = () => setIsWideScreen(mq.matches);
    sync();
    mq.addEventListener("change", sync);
    return () => mq.removeEventListener("change", sync);
  }, []);

  const effectiveView: "workbench" | "card" | "table" =
    view === "workbench" && !isWideScreen ? "card" : view;

  const resetFilters = () => {
    setSearchQuery("");
    setStatusFilter("all");
    setPlatformFilter("all");
  };

  const availablePlatforms = useMemo(() => {
    const set = new Set<PlatformKind>();
    for (const p of draft.profiles) {
      for (const ep of p.endpoints) set.add(ep.platform);
    }
    return Array.from(set);
  }, [draft.profiles]);

  useEffect(() => {
    if (platformFilter !== "all" && !availablePlatforms.includes(platformFilter)) {
      setPlatformFilter("all");
    }
  }, [platformFilter, availablePlatforms]);

  const hasActiveFilter = Boolean(
    searchQuery.trim() || statusFilter !== "all" || platformFilter !== "all",
  );
  const autoShowFilter = draft.profiles.length >= FILTER_AUTO_THRESHOLD;
  const showFilterBar = draft.profiles.length > 0 && (autoShowFilter || filterOpen || hasActiveFilter);

  const filteredProfiles = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return draft.profiles.filter((p) => {
      if (statusFilter === "enabled" && !p.enabled) return false;
      if (statusFilter === "disabled" && p.enabled) return false;
      if (platformFilter !== "all" && !p.endpoints.some((e) => e.platform === platformFilter)) {
        return false;
      }
      if (!q) return true;
      const hay = [
        p.name,
        p.id,
        p.gitUserName,
        p.gitUserEmail,
        p.notes ?? "",
        ...p.endpoints.flatMap((e) => [e.hostname, ...e.aliases, e.keyId, e.keyPath]),
      ]
        .join(" ")
        .toLowerCase();
      return hay.includes(q);
    });
  }, [draft.profiles, searchQuery, statusFilter, platformFilter]);

  useEffect(() => {
    if (!pendingFocusProfileId) return;
    const targetId = consumePendingFocusProfile();
    if (!targetId) return;
    // Clear active filters so the jumped-to profile is guaranteed to be rendered.
    setSearchQuery("");
    setStatusFilter("all");
    setPlatformFilter("all");
    setSelectedProfileId(targetId);
    setHighlightProfileId(targetId);
  }, [pendingFocusProfileId, consumePendingFocusProfile]);

  useEffect(() => {
    if (!highlightProfileId) return;
    const targetId = highlightProfileId;
    const raf = window.requestAnimationFrame(() => {
      document
        .querySelector<HTMLElement>(`[data-profile-id="${CSS.escape(targetId)}"]`)
        ?.scrollIntoView({ behavior: "smooth", block: "center" });
    });
    const timer = window.setTimeout(() => {
      setHighlightProfileId((curr) => (curr === targetId ? null : curr));
    }, 2400);
    return () => {
      window.cancelAnimationFrame(raf);
      window.clearTimeout(timer);
    };
  }, [highlightProfileId]);
  const isReadOnly = committed.protectionMode === "read_only";
  const readOnlyTip = zh
    ? "当前处于只读模式，请先切换防串号模式"
    : "Read-only mode active; switch guard mode first";
  const applyingTip = zh ? "正在应用配置，请稍候" : "Applying changes, please wait";
  const mutateDisabled = isReadOnly || applying;
  const mutateTip = isReadOnly ? readOnlyTip : applying ? applyingTip : undefined;
  const uncommittedTestTip = zh
    ? "该账号存在未生效的草稿变更，请先应用后再测试"
    : "Apply pending draft changes before testing this profile";
  const hasEnabledCommitted = committed.profiles.some((p) => p.enabled);

  const findPubKeyForProfile = (profile: Profile) => {
    for (const ep of profile.endpoints) {
      const km = matchSshKeyMeta(keys, ep.keyId, ep.keyPath, {
        os: health?.os,
        homeDir: health?.homeDir,
      });
      if (km?.publicKeyText) return km;
    }
    return undefined;
  };

  const mergeableSummary = useMemo(() => {
    let profiles = 0;
    let endpoints = 0;
    let scopes = 0;
    for (const p of draft.profiles) {
      const ce = countMergeableEndpoints(p);
      const cs = countMergeableScopes(p);
      if (ce > 0 || cs > 0) {
        profiles++;
        endpoints += ce;
        scopes += cs;
      }
    }
    return { profiles, endpoints, scopes, total: endpoints + scopes };
  }, [draft.profiles]);

  const mergeAllRedundant = async () => {
    if (applying) return;
    const next = structuredClone(draft);
    let mergedEp = 0;
    let mergedSc = 0;
    next.profiles = next.profiles.map((p) => {
      const r1 = mergeDuplicateEndpoints(p);
      mergedEp += r1.mergedCount;
      const r2 = mergeCompatibleScopes(r1.profile);
      mergedSc += r2.mergedCount;
      return r2.profile;
    });
    if (mergedEp === 0 && mergedSc === 0) return;
    const reasonParts: string[] = [];
    if (mergedEp > 0) {
      reasonParts.push(zh ? `${mergedEp} 条拆分端点` : `${mergedEp} split endpoint(s)`);
    }
    if (mergedSc > 0) {
      reasonParts.push(zh ? `${mergedSc} 条同类匹配规则` : `${mergedSc} similar scope(s)`);
    }
    const reason = zh
      ? `无损合并 ${reasonParts.join("与")}`
      : `Merge ${reasonParts.join(" & ")}`;
    await commitOrStage({
      nextConfig: next,
      reason,
      forceDiff: mergedEp > 0,
    });
  };

  const copyPubForProfile = async (profile: Profile) => {
    const keyMeta = findPubKeyForProfile(profile);
    if (!keyMeta?.publicKeyText) {
      addToast("warning", t.profiles.noPubKey);
      return;
    }
    try {
      const livePub = await api.readPublicKey(keyMeta.id);
      if (!livePub) {
        await refreshKeys();
        const fresh = useAppStore.getState().keys.find((item) => item.id === keyMeta.id);
        if (fresh?.hasPrivateKey) {
          addToast(
            "warning",
            zh
              ? `未在磁盘找到 ~/.ssh/${keyMeta.filename}.pub，已跳转到密钥页以便一键恢复`
              : `~/.ssh/${keyMeta.filename}.pub was not found on disk — jumped to SSH Keys to restore`,
          );
          navigateToKey(fresh.id);
        } else {
          addToast(
            "warning",
            zh
              ? `未在磁盘找到 ~/.ssh/${keyMeta.filename}.pub，且私钥已不存在，已刷新密钥列表`
              : `~/.ssh/${keyMeta.filename}.pub and its private key were not found on disk; key list refreshed`,
          );
        }
        return;
      }
      const ok = await copyToClipboard(livePub);
      if (livePub !== keyMeta.publicKeyText) {
        void refreshKeys();
      }
      addToast(
        ok ? "success" : "error",
        ok
          ? `${t.common.copied}: ${keyMeta.filename}.pub`
          : zh
            ? "复制失败，请重试"
            : "Failed to copy to clipboard",
      );
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    }
  };

  const toggleEnabled = async (profile: Profile, enabled: boolean) => {
    if (applying) return;
    const next = structuredClone(draft);
    const target = next.profiles.find((p) => p.id === profile.id);
    if (!target) return;
    target.enabled = enabled;
    await commitOrStage({
      nextConfig: next,
      reason: `${t.profiles.toggleReason}: ${profile.name}（${enabled ? t.common.enable : t.common.disable}）`,
    });
  };

  const deleteProfile = async (profile: Profile) => {
    if (applying) return;
    const next = structuredClone(draft);
    const prefix = `${profile.id}::`;
    next.profiles = next.profiles.filter((p) => p.id !== profile.id);
    next.customRules = next.customRules.filter((r) => r.profileId !== profile.id);
    next.disabledRuleConditions = next.disabledRuleConditions.filter(
      (c) => !c.startsWith(prefix),
    );
    next.ruleOrder = next.ruleOrder.filter((k) => !k.startsWith(prefix));
    if (next.defaultProfileId === profile.id) {
      next.defaultProfileId =
        next.profiles.find((p) => p.enabled)?.id ?? next.profiles[0]?.id ?? null;
    }
    await commitOrStage({
      nextConfig: next,
      reason: `${t.profiles.deleteReason}: ${profile.name}`,
      forceDiff: true,
    });
  };

  const runProfileTest = (profile: Profile) => {
    if (testingAll) return;
    const targets = profile.endpoints
      .map((ep) => ({
        ep,
        target: ep.isDefaultHost ? ep.hostname : ep.aliases[0] || ep.hostname,
      }))
      .filter((x) => Boolean(x.target));
    if (targets.length === 0) return;
    targets.forEach(({ ep, target }, idx) => {
      void testEndpoint(profile.id, ep.id, target, {
        openTerminal: true,
        focusTab: targets.length === 1 || idx === 0,
        replaceLogs: idx === 0,
      });
    });
    if (targets.length > 1) {
      setActiveTerminalTab("all");
    }
  };

  return (
    <div className="space-y-5">
      {/* Header */}
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1">
          <h1 className="text-[21px] font-semibold tracking-[-0.025em]">{t.profiles.title}</h1>
          <p className="mt-0.5 text-[12.5px] text-muted-foreground">{t.profiles.subtitle}</p>
        </div>
        <div className="flex flex-wrap items-center gap-2 shrink-0">
          <SegmentedControl<"workbench" | "card" | "table">
            size="sm"
            value={effectiveView}
            onChange={setView}
            options={
              isWideScreen
                ? [
                    { value: "workbench", label: zh ? "工作台" : "Split", icon: PanelLeft },
                    { value: "card", label: t.profiles.cardView, icon: LayoutGrid },
                    { value: "table", label: t.profiles.tableView, icon: List },
                  ]
                : [
                    { value: "card", label: t.profiles.cardView, icon: LayoutGrid },
                    { value: "table", label: t.profiles.tableView, icon: List },
                  ]
            }
          />
          {effectiveView !== "workbench" && draft.profiles.length > 0 && !autoShowFilter && (
            <Button
              variant={showFilterBar ? "secondary" : "outline"}
              size="icon"
              aria-label={zh ? "搜索与筛选账号" : "Search & filter profiles"}
              title={zh ? "搜索与筛选账号" : "Search & filter profiles"}
              onClick={() => {
                if (showFilterBar) {
                  setFilterOpen(false);
                  resetFilters();
                } else {
                  setFilterOpen(true);
                }
              }}
            >
              <Search className="h-3.5 w-3.5" />
            </Button>
          )}
          <Button
            variant="outline"
            onClick={() => void testAllEndpoints()}
            disabled={testingAll || !hasEnabledCommitted}
            title={
              !hasEnabledCommitted
                ? zh
                  ? "暂无已生效且启用的账号可测试"
                  : "No enabled applied profiles to test"
                : undefined
            }
          >
            <Activity className={cn("h-3.5 w-3.5", testingAll && "animate-pulse")} />
            {testingAll ? t.dashboard.testingAll : t.profiles.testAll}
          </Button>
          <Button
            disabled={mutateDisabled}
            title={mutateTip}
            onClick={onCreateProfile}
          >
            <Plus className="h-3.5 w-3.5" />
            {t.profiles.newProfile}
          </Button>
        </div>
      </div>

      {mergeableSummary.total > 0 && !isReadOnly && (
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-[10px] border border-border bg-muted/45 px-3.5 py-2.5">
          <div className="flex items-center gap-2 text-[12px] text-foreground/90 min-w-0 flex-1">
            <GitMerge className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
            <span>
              {zh
                ? `检测到 ${mergeableSummary.profiles} 个账号存在可合并项（${[
                    mergeableSummary.endpoints > 0
                      ? `${mergeableSummary.endpoints} 条同服务器配置`
                      : "",
                    mergeableSummary.scopes > 0
                      ? `${mergeableSummary.scopes} 条同类匹配规则`
                      : "",
                  ]
                    .filter(Boolean)
                    .join("、")}），合并后原功能 100% 保持不变。`
                : `${mergeableSummary.profiles} profile(s) can be simplified (${[
                    mergeableSummary.endpoints > 0
                      ? `${mergeableSummary.endpoints} split endpoint(s)`
                      : "",
                    mergeableSummary.scopes > 0
                      ? `${mergeableSummary.scopes} similar scope(s)`
                      : "",
                  ]
                    .filter(Boolean)
                    .join(", ")}) with zero behavior change.`}
            </span>
          </div>
          <Button
            size="xs"
            variant="default"
            className="shrink-0"
            disabled={applying}
            title={applying ? applyingTip : undefined}
            onClick={() => void mergeAllRedundant()}
          >
            <GitMerge className="h-3 w-3" />
            {mergeableSummary.endpoints > 0
              ? zh
                ? "一键合并并预览变更"
                : "Merge & Preview"
              : zh
                ? "一键合并同类规则"
                : "Merge Similar Rules"}
          </Button>
        </div>
      )}

      {effectiveView !== "workbench" && showFilterBar && (
        <div className="flex flex-wrap items-center gap-2">
          <div className="relative min-w-[200px] flex-1">
            <Search className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 h-3.5 w-3.5 text-muted-foreground" />
            <Input
              autoFocus={filterOpen && !autoShowFilter}
              className="pl-8 pr-7 text-[12px]"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape" && searchQuery) {
                  e.stopPropagation();
                  setSearchQuery("");
                }
              }}
              placeholder={
                zh
                  ? "搜索名称、邮箱、主机、别名或密钥..."
                  : "Search name, email, host, alias, or key..."
              }
            />
            {searchQuery && (
              <button
                type="button"
                aria-label={zh ? "清空搜索" : "Clear search"}
                onClick={() => setSearchQuery("")}
                className="absolute right-1.5 top-1/2 -translate-y-1/2 rounded p-0.5 text-muted-foreground/70 hover:bg-muted hover:text-foreground cursor-pointer"
              >
                <X className="h-3 w-3" />
              </button>
            )}
          </div>
          <SegmentedControl<"all" | "enabled" | "disabled">
            size="sm"
            value={statusFilter}
            onChange={setStatusFilter}
            options={[
              { value: "all", label: t.common.all },
              { value: "enabled", label: t.common.enabled },
              { value: "disabled", label: t.common.disabled },
            ]}
          />
          {availablePlatforms.length >= 2 && (
            <Select
              className="w-[136px] text-[12px]"
              value={platformFilter}
              onChange={(e) => setPlatformFilter(e.target.value as "all" | PlatformKind)}
            >
              <option value="all">{zh ? "全部平台" : "All platforms"}</option>
              {availablePlatforms.map((pk) => (
                <option key={pk} value={pk}>
                  {PLATFORM_PRESETS[pk].label}
                </option>
              ))}
            </Select>
          )}
          {hasActiveFilter && (
            <Button variant="ghost" size="xs" onClick={resetFilters}>
              {zh ? "重置" : "Reset"}
            </Button>
          )}
        </div>
      )}

      {draft.profiles.length === 0 ? (
        <Card className="empty-grid px-6 py-16 text-center">
          <div className="mx-auto mb-3.5 flex h-11 w-11 items-center justify-center rounded-[11px] border border-border bg-card surface-control">
            <Users className="h-5 w-5 text-muted-foreground" />
          </div>
          <h2 className="text-[14.5px] font-semibold">{t.profiles.emptyTitle}</h2>
          <p className="mx-auto mt-1 max-w-md text-[12.5px] text-muted-foreground">
            {t.profiles.emptyDesc}
          </p>
          <Button
            className="mt-5"
            disabled={mutateDisabled}
            title={mutateTip}
            onClick={onCreateProfile}
          >
            <Plus className="h-3.5 w-3.5" />
            {t.profiles.newProfile}
          </Button>
        </Card>
      ) : effectiveView === "workbench" ? (
        <ProfileWorkbench
          allProfilesCount={draft.profiles.length}
          filteredProfiles={filteredProfiles}
          selectedId={selectedProfileId}
          onSelect={setSelectedProfileId}
          searchQuery={searchQuery}
          onSearchChange={setSearchQuery}
          statusFilter={statusFilter}
          onStatusFilterChange={setStatusFilter}
          platformFilter={platformFilter}
          onPlatformFilterChange={setPlatformFilter}
          availablePlatforms={availablePlatforms}
          hasActiveFilter={hasActiveFilter}
          onResetFilters={resetFilters}
          findPubKeyForProfile={findPubKeyForProfile}
          mutateDisabled={mutateDisabled}
          mutateTip={mutateTip}
          uncommittedTestTip={uncommittedTestTip}
          onEditProfile={onEditProfile}
          onDeleteProfile={(p) => void deleteProfile(p)}
          onToggleEnabled={(p, enabled) => void toggleEnabled(p, enabled)}
          onRunProfileTest={runProfileTest}
          onCopyPub={(p) => void copyPubForProfile(p)}
        />
      ) : filteredProfiles.length === 0 ? (
        <Card className="px-6 py-12 text-center">
          <p className="text-[13px] text-muted-foreground">
            {zh ? "没有匹配的账号档案" : "No matching profiles"}
          </p>
          <Button variant="outline" size="xs" className="mt-3" onClick={resetFilters}>
            {zh ? "清除筛选" : "Clear filters"}
          </Button>
        </Card>
      ) : effectiveView === "card" ? (
        <div className="grid gap-4 lg:grid-cols-2 2xl:grid-cols-3">
          {filteredProfiles.map((p) => {
            const pRules = compiledRules.filter((r) => r.profileId === p.id && r.enabled);
            const pIssues = issues.filter(
              (i) => i.profileId === p.id && (i.severity === "error" || i.severity === "warning"),
            );
            const isFallback =
              draft.protectionMode === "default_fallback" && draft.defaultProfileId === p.id;
            const anyTesting = testingAll || p.endpoints.some((e) => testingEndpoints[e.id]);
            const allEndpointsSynced =
              p.endpoints.length > 0 &&
              p.endpoints.every((e) => isEndpointSynced(committed.profiles, p, e));
            const issueTooltip = pIssues
              .map((i) => (zh ? i.messageZh : i.messageEn))
              .join("\n");

            return (
              <Card
                key={p.id}
                data-profile-id={p.id}
                style={
                  highlightProfileId === p.id
                    ? ({ "--ring-focus": p.color } as CSSProperties)
                    : undefined
                }
                className={cn(
                  "flex flex-col justify-between p-4 transition-all",
                  !p.enabled && "opacity-60 grayscale-[0.3]",
                  highlightProfileId === p.id && "card-focus-highlight",
                )}
              >
                <div className="space-y-3">
                  {/* Top identity row */}
                  <div className="flex items-start justify-between gap-2">
                    <div className="flex items-start gap-2.5 min-w-0">
                      <span
                        className="mt-1 h-3 w-3 rounded-full shrink-0 ring-2 ring-background shadow-xs"
                        style={{ backgroundColor: p.color }}
                      />
                      <div className="min-w-0">
                        <div className="flex flex-wrap items-center gap-1.5">
                          <h3 className="text-[14px] font-semibold leading-tight truncate" title={p.name}>
                            {p.name}
                          </h3>
                          {p.enabled && !allEndpointsSynced && p.endpoints.length > 0 && (
                            <Badge variant="warning">{zh ? "待应用" : "Pending"}</Badge>
                          )}
                          {isFallback && (
                            <Badge variant="warning">{t.profiles.fallbackBadge}</Badge>
                          )}
                          {pIssues.length > 0 && (
                            <Badge
                              variant={
                                pIssues.some((i) => i.severity === "error")
                                  ? "destructive"
                                  : "warning"
                              }
                              title={issueTooltip || undefined}
                            >
                              <AlertTriangle className="h-3 w-3" />
                              {t.profiles.conflictBadge}
                            </Badge>
                          )}
                        </div>
                        <div
                          className="mt-0.5 text-[12px] text-muted-foreground truncate"
                          title={`${p.gitUserName} · ${p.gitUserEmail}`}
                        >
                          <span>{p.gitUserName}</span>
                          <span className="mx-1.5 opacity-50">·</span>
                          <span className="font-mono text-[11.5px]">{p.gitUserEmail}</span>
                        </div>
                      </div>
                    </div>
                    <Switch
                      checked={p.enabled}
                      disabled={mutateDisabled}
                      title={mutateTip ?? (p.enabled ? t.common.disable : t.common.enable)}
                      aria-label={`${p.name} ${p.enabled ? t.common.enabled : t.common.disabled}`}
                      onCheckedChange={(v) => void toggleEnabled(p, v)}
                    />
                  </div>

                  {/* Endpoints list (fold when a profile has > 2 endpoints) */}
                  {p.endpoints.length > 0 && (
                    <div className="space-y-2 rounded-lg border border-border/80 bg-muted/25 p-2.5">
                      {(expandedEndpoints[p.id] ? p.endpoints : p.endpoints.slice(0, 2)).map((ep) => {
                        const keyMeta = matchSshKeyMeta(keys, ep.keyId, ep.keyPath, {
                          os: health?.os,
                          homeDir: health?.homeDir,
                        });
                        const hasAliases = ep.aliases.some(
                          (a) => a.trim() && a.trim().toLowerCase() !== ep.hostname.trim().toLowerCase(),
                        );
                        const testRes = lastTests[ep.id];
                        return (
                          <div
                            key={ep.id}
                            className="space-y-1.5 border-b border-border/60 pb-2 last:border-b-0 last:pb-0 text-[11.5px]"
                          >
                            <div className="flex flex-wrap items-center justify-between gap-1.5">
                              <div className="flex min-w-0 items-center gap-1.5 font-mono font-medium">
                                <span
                                  className="text-foreground truncate max-w-[200px]"
                                  title={`${ep.hostname}${ep.port !== 22 ? `:${ep.port}` : ""}`}
                                >
                                  {ep.hostname}
                                  {ep.port !== 22 ? `:${ep.port}` : ""}
                                </span>
                                <PlatformBadge platform={ep.platform} />
                                {ep.isDefaultHost && (
                                  <Badge variant="info">{t.profiles.defaultHostBadge}</Badge>
                                )}
                              </div>
                              {testRes && (
                                <button
                                  type="button"
                                  onClick={() =>
                                    inspectEndpointTest(
                                      p.id,
                                      ep.id,
                                      ep.isDefaultHost ? ep.hostname : ep.aliases[0] || ep.hostname,
                                    )
                                  }
                                  className={cn(
                                    "inline-flex items-center gap-1 rounded px-1 py-0.5 font-mono text-[10.5px] shrink-0 transition-colors hover:bg-accent cursor-pointer",
                                    testRes.success
                                      ? "text-emerald-600 dark:text-emerald-400"
                                      : "text-red-600 dark:text-red-400",
                                  )}
                                  title={`${testRes.summary} · ${zh ? "点击在测试终端查看完整输出" : "Click to view output in test terminal"}`}
                                >
                                  <span
                                    className={cn(
                                      "h-1.5 w-1.5 rounded-full",
                                      testRes.success ? "bg-emerald-500" : "bg-red-500",
                                    )}
                                  />
                                  {testRes.success ? `${testRes.latencyMs}ms` : t.dashboard.failed}
                                </button>
                              )}
                            </div>

                            {hasAliases && (
                              <div className="flex flex-wrap items-center gap-1">
                                <span className="text-[11px] text-muted-foreground mr-0.5">
                                  {t.profiles.aliasLabel}:
                                </span>
                                <AliasChipList
                                  aliases={ep.aliases}
                                  excludeHost={ep.hostname}
                                  maxVisible={3}
                                  mode="inline"
                                  chipClassName="rounded-[5px] bg-card py-[1px] text-[10.5px] text-foreground"
                                />
                              </div>
                            )}

                            <div className="flex items-center gap-1.5 text-[11px] text-muted-foreground min-w-0">
                              <KeyRound className="h-3 w-3 shrink-0" />
                              {keyMeta ? (
                                <button
                                  type="button"
                                  onClick={() => navigateToKey(keyMeta.id)}
                                  title={`${ep.keyPath || ep.keyId} · ${zh ? "点击跳转到 SSH 密钥页查看" : "View in SSH Keys"}`}
                                  className="truncate font-mono text-left hover:text-foreground hover:underline underline-offset-2 cursor-pointer transition-colors"
                                >
                                  {ep.keyId || ep.keyPath}
                                </button>
                              ) : (
                                <span className="truncate font-mono" title={ep.keyPath || ep.keyId || undefined}>
                                  {ep.keyId || ep.keyPath || "—"}
                                </span>
                              )}
                              {keyMeta && (
                                <span
                                  className={cn(
                                    "h-1.5 w-1.5 rounded-full shrink-0",
                                    keyMeta.permissionOk ? "bg-emerald-500" : "bg-amber-500",
                                  )}
                                  title={keyMeta.permissionDetail}
                                />
                              )}
                            </div>
                          </div>
                        );
                      })}
                      {p.endpoints.length > 2 && (
                        <button
                          type="button"
                          onClick={() =>
                            setExpandedEndpoints((prev) => ({ ...prev, [p.id]: !prev[p.id] }))
                          }
                          className="w-full pt-1 text-center text-[11px] font-medium text-muted-foreground hover:text-foreground cursor-pointer transition-colors"
                        >
                          {expandedEndpoints[p.id]
                            ? zh
                              ? "收起多余连接"
                              : "Show fewer"
                            : zh
                              ? `展开其余 ${p.endpoints.length - 2} 个连接`
                              : `Show ${p.endpoints.length - 2} more endpoint(s)`}
                        </button>
                      )}
                    </div>
                  )}

                  {/* Metadata chips */}
                  <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
                    <button
                      type="button"
                      onClick={() => setPage("rules")}
                      className="cursor-pointer"
                    >
                      <Badge variant="outline" className="hover:border-foreground/30 transition-colors">
                        <span className="font-mono tabular-nums">{pRules.length}</span> {t.profiles.rulesCount}
                      </Badge>
                    </button>
                    {scanResult && (
                      <button
                        type="button"
                        onClick={() => navigateToRepos({ profileId: p.id })}
                        className="cursor-pointer"
                      >
                        <Badge variant="info" className="hover:opacity-85">
                          <span className="font-mono">
                            {scanResult.profileRepoCounts[p.id] ?? 0}
                          </span>{" "}
                          {t.profiles.reposCount}
                        </Badge>
                      </button>
                    )}
                    <Badge
                      variant="outline"
                      className="font-mono max-w-[200px] truncate"
                      title={`~/.gitconfig.d/${p.id}`}
                    >
                      ~/.gitconfig.d/{p.id}
                    </Badge>
                    <Badge variant="outline">
                      {p.routeStrategy === "ssh_command"
                        ? t.profiles.strategyCommand
                        : t.profiles.strategyAlias}
                    </Badge>
                    {p.signCommits && (
                      <Badge variant="success">{t.profiles.signedBadge}</Badge>
                    )}
                  </div>
                </div>

                {/* Footer actions */}
                <div className="mt-4 flex flex-wrap items-center justify-between gap-2 border-t border-border/70 pt-3">
                  <div className="flex items-center gap-1.5">
                    <Button
                      variant="outline"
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
                            : "Enable profile to test"
                          : p.endpoints.length === 0
                            ? zh
                              ? "尚未配置 SSH 连接"
                              : "No SSH endpoint configured"
                            : !allEndpointsSynced
                              ? uncommittedTestTip
                              : undefined
                      }
                      onClick={() => runProfileTest(p)}
                    >
                      <Activity className={cn("h-3 w-3", anyTesting && "animate-pulse")} />
                      {anyTesting ? "..." : t.profiles.testConn}
                    </Button>
                    <Button
                      variant="outline"
                      size="xs"
                      disabled={!findPubKeyForProfile(p)}
                      title={!findPubKeyForProfile(p) ? t.profiles.noPubKey : undefined}
                      onClick={() => void copyPubForProfile(p)}
                    >
                      <Copy className="h-3 w-3" />
                      {t.profiles.copyPub}
                    </Button>
                  </div>
                  <div className="flex items-center gap-1">
                    <Button
                      variant="ghost"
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
                      onClick={() => void deleteProfile(p)}
                      aria-label={t.common.delete}
                      title={mutateTip ?? t.common.delete}
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </Button>
                  </div>
                </div>
              </Card>
            );
          })}
        </div>
      ) : (
        <Card className="overflow-hidden">
          <div className="table-scroll-x w-full overflow-x-auto">
            <table className="w-full min-w-[880px] table-fixed border-separate border-spacing-0 text-left text-[12px]">
              <colgroup>
                <col className="w-[23%]" />
                <col className="w-[15%]" />
                <col className="w-[14%]" />
                <col />
                <col className="w-[46px]" />
                <col className="w-[52px]" />
                <col className="w-[228px]" />
              </colgroup>
              <thead>
                <tr className="bg-muted text-[11px] text-muted-foreground select-none">
                  <th className="whitespace-nowrap border-b border-border py-2.5 pl-4 pr-2.5 font-medium">
                    {t.dashboard.colAccount}
                  </th>
                  <th className="whitespace-nowrap border-b border-border px-2.5 py-2.5 font-medium">
                    {t.profiles.hostLabel}
                  </th>
                  <th className="whitespace-nowrap border-b border-border px-2.5 py-2.5 font-medium">
                    {t.profiles.aliasLabel}
                  </th>
                  <th className="whitespace-nowrap border-b border-border px-2.5 py-2.5 font-medium">
                    {t.profiles.keyLabel}
                  </th>
                  <th className="whitespace-nowrap border-b border-border px-1.5 py-2.5 text-center font-medium">
                    {zh ? "规则" : "Rules"}
                  </th>
                  <th className="whitespace-nowrap border-b border-border px-1.5 py-2.5 text-center font-medium">
                    {zh ? "状态" : "Status"}
                  </th>
                  <th className="sticky right-0 z-10 whitespace-nowrap border-b border-l border-border/60 bg-muted py-2.5 pl-2.5 pr-4 text-right font-medium shadow-[-6px_0_10px_-6px_rgba(0,0,0,0.12)] dark:shadow-[-8px_0_12px_-6px_rgba(0,0,0,0.45)]">
                    {t.dashboard.colAction}
                  </th>
                </tr>
              </thead>
              <tbody>
                {filteredProfiles.map((p) => {
                  const ep = p.endpoints[0];
                  const pRules = compiledRules.filter((r) => r.profileId === p.id && r.enabled);
                  const allAliases = Array.from(
                    new Set(
                      p.endpoints.flatMap((e) =>
                        e.aliases
                          .map((a) => a.trim())
                          .filter((a) => a && a.toLowerCase() !== e.hostname.trim().toLowerCase()),
                      ),
                    ),
                  );
                  const hostText = ep
                    ? `${ep.hostname}${ep.port !== 22 ? `:${ep.port}` : ""}${
                        p.endpoints.length > 1 ? ` (+${p.endpoints.length - 1})` : ""
                      }`
                    : "—";
                  const distinctKeys = Array.from(
                    new Set(
                      p.endpoints
                        .map((e) => e.keyId || e.keyPath.split(/[\\/]/).pop() || "")
                        .filter(Boolean),
                    ),
                  );
                  const keyName =
                    distinctKeys.length > 0
                      ? `${distinctKeys[0]}${distinctKeys.length > 1 ? ` (+${distinctKeys.length - 1})` : ""}`
                      : "";
                  const anyTesting = testingAll || p.endpoints.some((e) => testingEndpoints[e.id]);
                  const allEndpointsSynced =
                    p.endpoints.length > 0 &&
                    p.endpoints.every((e) => isEndpointSynced(committed.profiles, p, e));
                  const pIssues = issues.filter(
                    (i) => i.profileId === p.id && (i.severity === "error" || i.severity === "warning"),
                  );
                  const isFallback =
                    draft.protectionMode === "default_fallback" && draft.defaultProfileId === p.id;
                  const pubKeyMeta = findPubKeyForProfile(p);
                  const endpointTests = p.endpoints.map((e) => ({
                    ep: e,
                    target: e.isDefaultHost ? e.hostname : e.aliases[0] || e.hostname,
                    res: lastTests[e.id],
                  }));
                  const failedEndpointTest =
                    endpointTests.find((x) => x.res && !x.res.success) ?? null;
                  const passedEndpointCount = endpointTests.filter((x) => x.res?.success).length;
                  const spotlightEndpointTest =
                    failedEndpointTest ?? endpointTests.find((x) => Boolean(x.res)) ?? null;
                  const primaryKeyMeta = ep
                    ? matchSshKeyMeta(keys, ep.keyId, ep.keyPath, {
                        os: health?.os,
                        homeDir: health?.homeDir,
                      })
                    : undefined;
                  return (
                    <tr
                      key={p.id}
                      data-profile-id={p.id}
                      style={
                        highlightProfileId === p.id
                          ? ({ "--ring-focus": p.color } as CSSProperties)
                          : undefined
                      }
                      className={cn(
                        "group transition-colors hover:bg-muted/45",
                        !p.enabled && "opacity-55",
                        highlightProfileId === p.id && "row-focus-highlight",
                      )}
                    >
                      <td className="border-b border-border/70 py-3 pl-4 pr-2.5 align-middle group-last:border-b-0">
                        <div className="flex min-w-0 items-center gap-2">
                          <span
                            className="h-2.5 w-2.5 shrink-0 rounded-full"
                            style={{ backgroundColor: p.color }}
                          />
                          <div className="min-w-0 flex-1">
                            <div className="flex flex-wrap items-center gap-1">
                              <span className="truncate font-medium text-foreground" title={p.name}>
                                {p.name}
                              </span>
                              {p.enabled && !allEndpointsSynced && p.endpoints.length > 0 && (
                                <Badge variant="warning" className="px-1.5 py-0 text-[9.5px]">
                                  {zh ? "待应用" : "Pending"}
                                </Badge>
                              )}
                              {isFallback && (
                                <Badge variant="warning" className="px-1.5 py-0 text-[9.5px]">
                                  {t.profiles.fallbackBadge}
                                </Badge>
                              )}
                              {p.signCommits && (
                                <Badge variant="success" className="px-1.5 py-0 text-[9.5px]">
                                  {t.profiles.signedBadge}
                                </Badge>
                              )}
                              {pIssues.length > 0 && (
                                <Badge
                                  variant={
                                    pIssues.some((i) => i.severity === "error")
                                      ? "destructive"
                                      : "warning"
                                  }
                                  className="px-1.5 py-0 text-[9.5px]"
                                  title={pIssues
                                    .map((i) => (zh ? i.messageZh : i.messageEn))
                                    .join("\n")}
                                >
                                  <AlertTriangle className="h-2.5 w-2.5" />
                                  {t.profiles.conflictBadge}
                                </Badge>
                              )}
                            </div>
                            <div
                              className="truncate font-mono text-[10.5px] text-muted-foreground"
                              title={`${p.gitUserName} · ${p.gitUserEmail}`}
                            >
                              {p.gitUserName} · {p.gitUserEmail}
                            </div>
                          </div>
                        </div>
                      </td>
                      <td className="border-b border-border/70 px-2.5 py-3 align-middle group-last:border-b-0">
                        <span
                          className="block truncate font-mono text-[11.5px] text-foreground"
                          title={hostText !== "—" ? hostText : undefined}
                        >
                          {hostText}
                        </span>
                      </td>
                      <td className="border-b border-border/70 px-2.5 py-3 align-middle group-last:border-b-0">
                        {allAliases.length > 0 ? (
                          <div className="flex flex-wrap items-center gap-1">
                            <AliasChipList
                              aliases={allAliases}
                              maxVisible={2}
                              mode="popover"
                              showCopyIcon={false}
                              maxChipWidthClass="max-w-full"
                              chipClassName="rounded-[5px] bg-card py-[1px] text-[10.5px] text-foreground"
                            />
                          </div>
                        ) : (
                          <span className="font-mono text-[11px] text-muted-foreground/60">—</span>
                        )}
                      </td>
                      <td className="border-b border-border/70 px-2.5 py-3 align-middle group-last:border-b-0">
                        {primaryKeyMeta && keyName ? (
                          <button
                            type="button"
                            onClick={() => navigateToKey(primaryKeyMeta.id)}
                            className="block max-w-full truncate font-mono text-[11px] text-muted-foreground text-left hover:text-foreground hover:underline underline-offset-2 cursor-pointer transition-colors"
                            title={`${keyName} · ${zh ? "点击跳转到 SSH 密钥页查看" : "View in SSH Keys"}`}
                          >
                            {keyName}
                          </button>
                        ) : (
                          <span
                            className="block truncate font-mono text-[11px] text-muted-foreground"
                            title={keyName || undefined}
                          >
                            {keyName || "—"}
                          </span>
                        )}
                      </td>
                      <td className="whitespace-nowrap border-b border-border/70 px-1.5 py-3 text-center align-middle group-last:border-b-0">
                        <button
                          type="button"
                          onClick={() => setPage("rules")}
                          className="inline-flex min-w-[24px] items-center justify-center rounded px-1.5 py-0.5 font-mono text-[11.5px] tabular-nums text-muted-foreground hover:bg-accent hover:text-foreground cursor-pointer transition-colors"
                        >
                          {pRules.length}
                        </button>
                      </td>
                      <td className="whitespace-nowrap border-b border-border/70 px-1.5 py-3 text-center align-middle group-last:border-b-0">
                        <div className="inline-flex items-center justify-center">
                          <Switch
                            checked={p.enabled}
                            disabled={mutateDisabled}
                            title={mutateTip ?? (p.enabled ? t.common.disable : t.common.enable)}
                            aria-label={`${p.name} ${p.enabled ? t.common.enabled : t.common.disabled}`}
                            onCheckedChange={(v) => void toggleEnabled(p, v)}
                          />
                        </div>
                      </td>
                      <td className="sticky right-0 z-[5] whitespace-nowrap border-b border-l border-border/70 bg-card group-hover:bg-muted py-3 pl-2.5 pr-4 text-right align-middle shadow-[-6px_0_10px_-6px_rgba(0,0,0,0.12)] dark:shadow-[-8px_0_12px_-6px_rgba(0,0,0,0.45)] transition-colors group-last:border-b-0">
                        <div className="inline-flex items-center justify-end gap-0.5">
                          {spotlightEndpointTest?.res && !anyTesting && (
                            <button
                              type="button"
                              onClick={() =>
                                inspectEndpointTest(
                                  p.id,
                                  spotlightEndpointTest.ep.id,
                                  spotlightEndpointTest.target,
                                )
                              }
                              title={`${spotlightEndpointTest.res.summary} · ${zh ? "点击在测试终端查看完整输出" : "Click to inspect output in test terminal"}`}
                              className={cn(
                                "inline-flex items-center gap-1 rounded px-1.5 py-0.5 font-mono text-[10.5px] tabular-nums transition-colors hover:bg-accent cursor-pointer",
                                failedEndpointTest
                                  ? "text-red-600 dark:text-red-400"
                                  : "text-emerald-600 dark:text-emerald-400",
                              )}
                            >
                              <span
                                className={cn(
                                  "h-1.5 w-1.5 rounded-full shrink-0",
                                  failedEndpointTest ? "bg-red-500" : "bg-emerald-500",
                                )}
                              />
                              <span>
                                {failedEndpointTest
                                  ? t.dashboard.failed
                                  : p.endpoints.length > 1
                                    ? `${passedEndpointCount}/${p.endpoints.length}`
                                    : `${spotlightEndpointTest.res.latencyMs}ms`}
                              </span>
                            </button>
                          )}
                          <Button
                            variant="ghost"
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
                                  ? "账号已停用，启用后可测试"
                                  : "Enable profile to test"
                                : p.endpoints.length === 0
                                  ? zh
                                    ? "尚未配置 SSH 连接"
                                    : "No SSH endpoint"
                                  : !allEndpointsSynced
                                    ? uncommittedTestTip
                                    : t.profiles.testConn
                            }
                            onClick={() => runProfileTest(p)}
                          >
                            {anyTesting ? "..." : t.dashboard.testOne}
                          </Button>
                          <Button
                            variant="ghost"
                            size="icon-sm"
                            disabled={!pubKeyMeta}
                            aria-label={t.profiles.copyPub}
                            title={
                              pubKeyMeta
                                ? `${t.profiles.copyPub} (${pubKeyMeta.filename}.pub)`
                                : t.profiles.noPubKey
                            }
                            onClick={() => void copyPubForProfile(p)}
                            className="text-muted-foreground enabled:hover:text-foreground"
                          >
                            <Copy className="h-3.5 w-3.5" />
                          </Button>
                          <Button
                            variant="ghost"
                            size="xs"
                            disabled={mutateDisabled}
                            title={mutateTip}
                            onClick={() => onEditProfile(p)}
                          >
                            {t.common.edit}
                          </Button>
                          <Button
                            variant="ghost"
                            size="icon-sm"
                            disabled={mutateDisabled}
                            aria-label={t.common.delete}
                            title={mutateTip ?? t.common.delete}
                            onClick={() => void deleteProfile(p)}
                            className="text-muted-foreground enabled:hover:text-red-500"
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                          </Button>
                        </div>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </Card>
      )}
    </div>
  );
}
