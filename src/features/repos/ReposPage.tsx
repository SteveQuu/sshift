import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  AlertCircle,
  AlertTriangle,
  ArrowLeftRight,
  ChevronDown,
  ChevronRight,
  Code2,
  Download,
  Eraser,
  FolderGit2,
  FolderOpen,
  FolderPlus,
  GitMerge,
  KeyRound,
  RefreshCw,
  Search,
  Terminal,
  Upload,
  X,
} from "lucide-react";
import { OverflowChipList } from "@/components/OverflowList";
import {
  Badge,
  Button,
  Card,
  InfoTip,
  Input,
  Modal,
  Select,
  useTopOverlayEscape,
} from "@/components/ui";
import { PublishRepoModal } from "@/features/repos/PublishRepoModal";
import { RepoSwitchModal } from "@/features/repos/RepoSwitchModal";
import { api } from "@/lib/ipc";
import {
  cn,
  hasRepoIssue,
  isTauriRuntime,
  parseBackendError,
  pickDirectory,
  uid,
} from "@/lib/utils";
import { useAppStore, useI18n } from "@/stores/appStore";
import type {
  InstalledEditor,
  OpenTargetApp,
  ParentMergeSuggestion,
  ScannedRepo,
} from "@/types/models";

export function ReposPage() {
  const { zh, t } = useI18n();
  const health = useAppStore((s) => s.health);
  const settings = useAppStore((s) => s.settings);
  const draft = useAppStore((s) => s.draftConfig);
  const keys = useAppStore((s) => s.keys);
  const scanResult = useAppStore((s) => s.scanResult);
  const scanning = useAppStore((s) => s.scanningRepos);
  const scanError = useAppStore((s) => s.scanError);
  const filter = useAppStore((s) => s.repoFilter);
  const setFilter = useAppStore((s) => s.setRepoFilter);
  const scanRepos = useAppStore((s) => s.scanRepos);
  const saveSettings = useAppStore((s) => s.saveSettings);
  const setShowCloneModal = useAppStore((s) => s.setShowCloneModal);
  const openDiffPreview = useAppStore((s) => s.openDiffPreview);
  const navigateToProfile = useAppStore((s) => s.navigateToProfile);
  const navigateToKey = useAppStore((s) => s.navigateToKey);
  const addToast = useAppStore((s) => s.addToast);

  const [installedEditors, setInstalledEditors] = useState<InstalledEditor[] | null>(null);
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  const [selected, setSelected] = useState<Record<string, boolean>>({});
  const [switchTargets, setSwitchTargets] = useState<ScannedRepo[]>([]);
  const [clearTargets, setClearTargets] = useState<ScannedRepo[]>([]);
  const [clearing, setClearing] = useState(false);
  const [publishOpen, setPublishOpen] = useState(false);
  const [openMenu, setOpenMenu] = useState<{
    repoPath: string;
    right: number;
    top: number;
    above: boolean;
  } | null>(null);
  const openMenuElRef = useRef<HTMLDivElement>(null);
  const openMenuTriggerRef = useRef<HTMLButtonElement | null>(null);
  const lastAutoScanKeyRef = useRef<string | null>(null);
  const closeOpenMenu = useCallback(() => setOpenMenu(null), []);

  useTopOverlayEscape(openMenu !== null, closeOpenMenu);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    let cancelled = false;
    void api
      .listInstalledEditors()
      .then((list) => {
        if (!cancelled) setInstalledEditors(list);
      })
      .catch(() => {
        // Safe fallback to static editor list
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const fileManagerLabel =
    health?.os === "macos" ? t.repos.openFinder : t.repos.openExplorer;

  const repoOpenMenuItems = useMemo(() => {
    const baseItems: Array<{
      target: OpenTargetApp;
      label: string;
      icon: React.ReactNode;
    }> = [
      {
        target: "file_manager",
        label: fileManagerLabel,
        icon: <FolderOpen className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />,
      },
      {
        target: "terminal",
        label: t.repos.openTerminal,
        icon: <Terminal className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />,
      },
    ];
    const editorIds = installedEditors
      ? new Set(installedEditors.map((e) => e.id.toLowerCase()))
      : null;
    const hasVsCode = editorIds?.has("vscode") ?? false;
    const hasIdea = editorIds?.has("idea") ?? false;
    const showBothFallback = !editorIds || (!hasVsCode && !hasIdea);
    if (showBothFallback || hasVsCode) {
      baseItems.push({
        target: "vs_code",
        label:
          installedEditors?.find((e) => e.id.toLowerCase() === "vscode")?.name ??
          t.repos.openVscode,
        icon: <Code2 className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />,
      });
    }
    if (showBothFallback || hasIdea) {
      baseItems.push({
        target: "idea",
        label:
          installedEditors?.find((e) => e.id.toLowerCase() === "idea")?.name ??
          t.repos.openIdea,
        icon: (
          <span className="inline-flex h-3.5 w-3.5 shrink-0 items-center justify-center font-mono text-[9.5px] font-bold text-muted-foreground">
            IJ
          </span>
        ),
      });
    }
    return baseItems;
  }, [installedEditors, fileManagerLabel, t.repos.openTerminal, t.repos.openVscode, t.repos.openIdea]);

  useEffect(() => {
    if (!openMenu) return;
    const onPointerDown = (e: MouseEvent) => {
      const target = e.target as Node;
      if (
        openMenuElRef.current?.contains(target) ||
        openMenuTriggerRef.current?.contains(target)
      ) {
        return;
      }
      setOpenMenu(null);
    };
    const onDismiss = () => setOpenMenu(null);
    window.addEventListener("mousedown", onPointerDown);
    window.addEventListener("scroll", onDismiss, true);
    window.addEventListener("resize", onDismiss);
    return () => {
      window.removeEventListener("mousedown", onPointerDown);
      window.removeEventListener("scroll", onDismiss, true);
      window.removeEventListener("resize", onDismiss);
    };
  }, [openMenu !== null]);

  const toggleOpenMenu = (repoPath: string, btn: HTMLButtonElement) => {
    if (openMenu?.repoPath === repoPath) {
      setOpenMenu(null);
      openMenuTriggerRef.current = null;
      return;
    }
    const rect = btn.getBoundingClientRect();
    const spaceBelow = window.innerHeight - rect.bottom;
    const above = spaceBelow < 180 && rect.top > spaceBelow;
    openMenuTriggerRef.current = btn;
    setOpenMenu({
      repoPath,
      right: Math.max(12, window.innerWidth - rect.right),
      top: above ? rect.top - 5 : rect.bottom + 5,
      above,
    });
  };

  const committed = useAppStore((s) => s.committedConfig);
  const isReadOnly = committed.protectionMode === "read_only";
  const repos = scanResult?.repos ?? [];

  const normalizeRootPath = (raw: string) => {
    let p = raw.trim().replace(/\\/g, "/").replace(/\/+$/, "");
    if (health?.homeDir) {
      const home = health.homeDir.replace(/\\/g, "/").replace(/\/+$/, "");
      if (p === "~") p = home;
      else if (p.startsWith("~/")) p = `${home}/${p.slice(2)}`;
    }
    return p.toLowerCase();
  };

  const autoScanKey = `${settings.scanRoots.join("\0")}:${settings.scanMaxDepth}`;

  // Auto-scan at most once per roots/depth configuration when no cached scan result or error exists
  useEffect(() => {
    if (settings.scanRoots.length === 0) {
      lastAutoScanKeyRef.current = null;
      return;
    }
    if (scanResult || scanning || scanError) return;
    if (lastAutoScanKeyRef.current === autoScanKey) return;
    lastAutoScanKeyRef.current = autoScanKey;
    void scanRepos();
  }, [settings.scanRoots.length, autoScanKey, scanResult, scanning, scanError, scanRepos]);

  // Reset stale filters if a scan root, profile, or key was removed
  useEffect(() => {
    const patch: Partial<typeof filter> = {};
    if (filter.profileId && !draft.profiles.some((p) => p.id === filter.profileId)) {
      patch.profileId = "";
    }
    if (filter.keyId && !keys.some((k) => k.id === filter.keyId)) {
      patch.keyId = "";
    }
    if (filter.rootDir && !repos.some((r) => r.rootDir === filter.rootDir) && !scanning) {
      patch.rootDir = "";
    }
    if (Object.keys(patch).length > 0) setFilter(patch);
  }, [draft.profiles, keys, repos, scanning, filter.profileId, filter.keyId, filter.rootDir, setFilter]);

  const handleAddRoot = async () => {
    try {
      const picked = await pickDirectory(t.repos.rootsLabel);
      if (!picked) return;
      const normPicked = normalizeRootPath(picked);
      if (settings.scanRoots.some((r) => normalizeRootPath(r) === normPicked)) {
        setFilter({ mode: "all", rootDir: "" });
        void scanRepos();
        return;
      }
      const nextRoots = [...settings.scanRoots, picked];
      const ok = await saveSettings({ scanRoots: nextRoots });
      if (!ok) return;
      setFilter({ mode: "all", rootDir: "" });
      void scanRepos({ roots: nextRoots });
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    }
  };

  const handleRemoveRoot = async (root: string) => {
    const nextRoots = settings.scanRoots.filter((r) => r !== root);
    const ok = await saveSettings({ scanRoots: nextRoots });
    if (!ok) return;
    if (filter.rootDir && normalizeRootPath(filter.rootDir) === normalizeRootPath(root)) {
      setFilter({ rootDir: "" });
    }
    setSelected({});
    void scanRepos({ roots: nextRoots });
  };

  const handleDepthChange = async (depth: number) => {
    const ok = await saveSettings({ scanMaxDepth: depth });
    if (!ok) return;
    if (settings.scanRoots.length > 0) {
      void scanRepos({ maxDepth: depth });
    }
  };

  const counts = useMemo(() => {
    let issues = 0;
    let missing = 0;
    let override = 0;
    let conflict = 0;
    for (const r of repos) {
      if (hasRepoIssue(r)) issues++;
      if (r.identitySource === "missing") missing++;
      if (r.identitySource === "local_override") override++;
      if (r.hasConflict || r.sshIdentityMismatch) conflict++;
    }
    return { all: repos.length, issues, missing, override, conflict };
  }, [repos]);

  const filtered = useMemo(() => {
    const q = filter.query.trim().toLowerCase();
    return repos.filter((r) => {
      if (filter.mode === "issues" && !hasRepoIssue(r)) return false;
      if (filter.mode === "missing" && r.identitySource !== "missing") return false;
      if (filter.mode === "override" && r.identitySource !== "local_override") return false;
      if (filter.mode === "conflict" && !r.hasConflict && !r.sshIdentityMismatch) return false;
      if (filter.profileId && r.matchedProfileId !== filter.profileId) return false;
      if (filter.keyId && !r.resolvedKeyIds.includes(filter.keyId)) return false;
      if (filter.rootDir && r.rootDir !== filter.rootDir) return false;
      if (q) {
        const hay = [
          r.name,
          r.displayPath,
          r.effectiveName ?? "",
          r.effectiveEmail ?? "",
          r.matchedProfileName ?? "",
          ...r.remotes.map((rm) => rm.url),
        ]
          .join(" ")
          .toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [repos, filter]);

  const selectedRepos = useMemo(
    () => repos.filter((r) => selected[r.path]),
    [repos, selected],
  );
  const allVisibleSelected =
    filtered.length > 0 && filtered.every((r) => selected[r.path]);

  const toggleSelectAllVisible = () => {
    if (allVisibleSelected) {
      const next = { ...selected };
      for (const r of filtered) delete next[r.path];
      setSelected(next);
    } else {
      const next = { ...selected };
      for (const r of filtered) next[r.path] = true;
      setSelected(next);
    }
  };

  const handleOpenExternal = async (repoPath: string, app: OpenTargetApp) => {
    try {
      await api.openRepoExternal(repoPath, app);
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    }
  };

  const executeClearOverrides = async () => {
    if (clearTargets.length === 0) return;
    setClearing(true);
    try {
      const res = await api.clearReposLocalOverride(
        clearTargets.map((r) => r.path),
        true,
      );
      addToast(
        res.failed === 0 ? "success" : "warning",
        zh
          ? `已清除 ${res.succeeded}/${res.total} 个仓库的局部身份覆盖`
          : `Cleared local overrides on ${res.succeeded}/${res.total} repo(s)`,
      );
      setClearTargets([]);
      setSelected({});
      void scanRepos();
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    } finally {
      setClearing(false);
    }
  };

  const applyMergeSuggestion = async (sug: ParentMergeSuggestion) => {
    const next = structuredClone(draft);
    const prof = next.profiles.find((p) => p.id === sug.profileId);
    if (!prof) return;

    const toRemove = new Set(sug.rulePatterns.map((p) => p.replace(/\\/g, "/").toLowerCase()));
    const norm = (s: string) => {
      const c = s.trim().replace(/\\/g, "/");
      return (c.endsWith("/") ? c : `${c}/`).toLowerCase();
    };

    for (const sc of prof.scopes) {
      if (sc.kind === "gitdir") {
        sc.values = sc.values.filter((v) => !toRemove.has(norm(v)));
      }
    }
    prof.scopes = prof.scopes.filter((sc) => sc.kind !== "gitdir" || sc.values.length > 0);
    next.customRules = next.customRules.filter(
      (cr) =>
        !(
          cr.profileId === sug.profileId &&
          cr.kind === "gitdir" &&
          toRemove.has(norm(cr.pattern))
        ),
    );

    let targetScope = prof.scopes.find((s) => s.kind === "gitdir" && s.enabled);
    if (!targetScope) {
      targetScope = {
        id: uid("sc"),
        endpointId: null,
        kind: "gitdir",
        values: [],
        protocols: [],
        caseInsensitiveVariants: false,
        autoRewriteUrl: false,
        enabled: true,
      };
      prof.scopes.push(targetScope);
    }
    const normParent = sug.displayParentDir.trim().replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();
    if (
      !targetScope.values.some(
        (v) => v.trim().replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase() === normParent,
      )
    ) {
      targetScope.values.push(sug.displayParentDir);
    }

    await openDiffPreview({
      config: next,
      reason: zh
        ? `合并 ${sug.rulePatterns.length} 条单仓规则为父目录 ${sug.displayParentDir}`
        : `Merge ${sug.rulePatterns.length} repo rules into ${sug.displayParentDir}`,
      forced: true,
    });
  };

  const uniqueRoots = useMemo(
    () => Array.from(new Set(repos.map((r) => r.rootDir))),
    [repos],
  );

  return (
    <div className="space-y-4">
      {/* Page Header */}
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h1 className="text-[21px] font-semibold tracking-[-0.025em]">{t.repos.title}</h1>
          <p className="mt-0.5 text-[12.5px] text-muted-foreground">{t.repos.subtitle}</p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Button
            variant="outline"
            disabled={scanning || settings.scanRoots.length === 0}
            onClick={() => void scanRepos()}
          >
            <RefreshCw className={cn("h-3.5 w-3.5", scanning && "animate-spin")} />
            {scanning ? t.repos.scanning : t.repos.scanNow}
          </Button>
          <Button
            variant="outline"
            disabled={committed.profiles.length === 0}
            title={
              committed.profiles.length === 0
                ? draft.profiles.length > 0
                  ? zh
                    ? "你有暂存中的草稿账号尚未写入磁盘，请先点击顶部「待应用」后再推送项目"
                    : "Apply your staged draft profile(s) first before publishing"
                  : zh
                    ? "请先新建并应用至少一个账号档案"
                    : "Create and apply a profile first"
                : undefined
            }
            onClick={() => setPublishOpen(true)}
          >
            <Upload className="h-3.5 w-3.5" />
            {zh ? "推送本地项目" : "Publish Local"}
          </Button>
          <Button onClick={() => setShowCloneModal(true)}>
            <Download className="h-3.5 w-3.5" />
            {t.repos.smartClone}
          </Button>
        </div>
      </div>

      {/* Scan Roots Strip */}
      <Card className="p-3.5 space-y-2.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-1.5 min-w-0">
            <span className="text-[11.5px] font-medium text-muted-foreground mr-1">
              {t.repos.rootsLabel}:
            </span>
            <OverflowChipList
              items={settings.scanRoots}
              maxVisible={4}
              getHiddenLabel={(r) => r}
              renderItem={(root) => (
                <span
                  key={root}
                  title={root}
                  className="inline-flex max-w-full items-center gap-1 rounded-md border border-border bg-muted/70 px-2 py-0.5 font-mono text-[11px]"
                >
                  <span className="truncate max-w-[260px]">{root}</span>
                  <button
                    type="button"
                    aria-label={zh ? `移除目录 ${root}` : `Remove folder ${root}`}
                    onClick={() => void handleRemoveRoot(root)}
                    className="shrink-0 text-muted-foreground hover:text-foreground cursor-pointer"
                  >
                    <X className="h-3 w-3" />
                  </button>
                </span>
              )}
            />
            <Button variant="subtle" size="xs" onClick={() => void handleAddRoot()}>
              <FolderPlus className="h-3 w-3" />
              {t.repos.addRoot.replace(/^\+\s*/, "")}
            </Button>
          </div>

          <div className="flex items-center gap-3 shrink-0">
            <div className="flex items-center gap-1.5 text-[11.5px] text-muted-foreground">
              <span>{t.repos.maxDepth}:</span>
              <Select
                className="h-[24px] w-14 font-mono text-[11px]"
                value={settings.scanMaxDepth}
                onChange={(e) => void handleDepthChange(Number(e.target.value))}
              >
                {[2, 3, 4, 5, 6, 8].map((d) => (
                  <option key={d} value={d}>
                    {d}
                  </option>
                ))}
              </Select>
            </div>
            {scanResult && settings.scanRoots.length > 0 && (
              <span className="font-mono text-[11px] text-muted-foreground">
                {scanResult.repos.length} {t.repos.scannedSummary} · {scanResult.skippedDirs}{" "}
                {t.repos.skippedDirs} · {scanResult.durationMs}ms
              </span>
            )}
          </div>
        </div>
      </Card>

      {/* Safe Parent Directory Merge Suggestions */}
      {scanResult && scanResult.mergeSuggestions.length > 0 && (
        <Card className="border-foreground/15 bg-card p-4 space-y-2.5">
          <div className="flex items-center gap-2 text-[12.5px] font-semibold text-foreground">
            <GitMerge className="h-4 w-4 text-emerald-600 dark:text-emerald-400" />
            {t.repos.mergeTitle}
          </div>
          <p className="text-[11.5px] text-muted-foreground">{t.repos.mergeDesc}</p>
          <div className="space-y-1.5">
            {scanResult.mergeSuggestions.map((sug) => (
              <div
                key={`${sug.parentDir}-${sug.profileId}`}
                className="flex flex-wrap items-center justify-between gap-2 rounded-[8px] border border-border bg-muted/45 px-3 py-2 text-[12px]"
              >
                <div className="flex flex-wrap items-center gap-2 min-w-0">
                  <span
                    className="h-2.5 w-2.5 rounded-full shrink-0"
                    style={{ backgroundColor: sug.profileColor }}
                  />
                  <span className="font-medium">{sug.profileName}</span>
                  <span className="font-mono text-[11.5px] text-foreground">
                    {sug.displayParentDir}
                  </span>
                  <Badge variant="outline" className="font-mono text-[10px]">
                    {sug.rulePatterns.length} → 1
                  </Badge>
                </div>
                <Button
                  variant="subtle"
                  size="xs"
                  disabled={isReadOnly}
                  onClick={() => void applyMergeSuggestion(sug)}
                >
                  <GitMerge className="h-3 w-3" />
                  {t.repos.mergeBtn}
                </Button>
              </div>
            ))}
          </div>
        </Card>
      )}

      {settings.scanRoots.length === 0 ? (
        <Card className="empty-grid px-6 py-16 text-center">
          <div className="mx-auto mb-3.5 flex h-11 w-11 items-center justify-center rounded-[11px] border border-border bg-card surface-control">
            <FolderGit2 className="h-5 w-5 text-muted-foreground" />
          </div>
          <h2 className="text-[14.5px] font-semibold">{t.repos.noRootsTitle}</h2>
          <p className="mx-auto mt-1 max-w-md text-[12.5px] text-muted-foreground">
            {t.repos.noRootsDesc}
          </p>
          <div className="mt-5 flex justify-center gap-2">
            <Button onClick={() => void handleAddRoot()}>
              <FolderPlus className="h-3.5 w-3.5" />
              {t.repos.addRoot.replace(/^\+\s*/, "")}
            </Button>
            <Button variant="outline" onClick={() => setShowCloneModal(true)}>
              <Download className="h-3.5 w-3.5" />
              {t.repos.smartClone}
            </Button>
          </div>
        </Card>
      ) : (
        <>
          {/* Filters Toolbar */}
          <div className="space-y-2.5">
            <div className="flex flex-wrap items-center gap-1.5">
              {(
                [
                  { id: "all", label: t.repos.filterAll, count: counts.all },
                  {
                    id: "issues",
                    label: t.repos.filterIssues,
                    count: counts.issues,
                    warn: counts.issues > 0,
                  },
                  {
                    id: "missing",
                    label: t.repos.filterMissing,
                    count: counts.missing,
                    warn: counts.missing > 0,
                  },
                  { id: "override", label: t.repos.filterOverride, count: counts.override },
                  {
                    id: "conflict",
                    label: t.repos.filterConflict,
                    count: counts.conflict,
                    warn: counts.conflict > 0,
                  },
                ] as const
              ).map((pill) => {
                const active = filter.mode === pill.id;
                return (
                  <button
                    key={pill.id}
                    type="button"
                    onClick={() => setFilter({ mode: pill.id })}
                    className={cn(
                      "inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-[11.5px] font-medium transition-all cursor-pointer tabular-nums",
                      active
                        ? "border-primary bg-primary text-primary-foreground shadow-xs"
                        : "border-border bg-card text-muted-foreground hover:text-foreground hover:border-input",
                    )}
                  >
                    <span>{pill.label}</span>
                    <span
                      className={cn(
                        "font-mono text-[10.5px]",
                        "warn" in pill && pill.warn && !active
                          ? "text-amber-600 dark:text-amber-400 font-semibold"
                          : "opacity-75",
                      )}
                    >
                      {pill.count}
                    </span>
                  </button>
                );
              })}
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <div className="relative flex-1 min-w-[220px]">
                <Search className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 h-3.5 w-3.5 text-muted-foreground" />
                <Input
                  className="pl-8 text-[12px]"
                  value={filter.query}
                  onChange={(e) => setFilter({ query: e.target.value })}
                  placeholder={t.repos.searchPh}
                />
              </div>

              <Select
                className="w-[165px] text-[12px]"
                value={filter.profileId}
                onChange={(e) => setFilter({ profileId: e.target.value })}
              >
                <option value="">{t.repos.allProfiles}</option>
                {draft.profiles.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name} ({scanResult?.profileRepoCounts[p.id] ?? 0})
                  </option>
                ))}
              </Select>

              <Select
                className="w-[175px] font-mono text-[11.5px]"
                value={filter.keyId}
                onChange={(e) => setFilter({ keyId: e.target.value })}
              >
                <option value="">{t.repos.allKeys}</option>
                {keys.map((k) => (
                  <option key={k.id} value={k.id}>
                    {k.filename} ({scanResult?.keyRepoCounts[k.id] ?? 0})
                  </option>
                ))}
              </Select>

              {uniqueRoots.length > 1 && (
                <Select
                  className="w-[160px] font-mono text-[11.5px]"
                  value={filter.rootDir}
                  onChange={(e) => setFilter({ rootDir: e.target.value })}
                >
                  <option value="">{t.repos.allRoots}</option>
                  {uniqueRoots.map((rt) => (
                    <option key={rt} value={rt}>
                      {rt}
                    </option>
                  ))}
                </Select>
              )}

              {filtered.length > 0 && (
                <Button variant="ghost" size="xs" onClick={toggleSelectAllVisible}>
                  {allVisibleSelected ? t.repos.clearSelection : t.repos.selectAll}
                </Button>
              )}
            </div>
          </div>

          {/* Batch Action Bar */}
          {selectedRepos.length > 0 && (
            <div className="sticky top-2 z-20 flex flex-wrap items-center justify-between gap-2 rounded-[9px] border border-foreground/20 bg-card/95 backdrop-blur-sm px-3.5 py-2 text-[12px] surface-control shadow-sm">
              <span className="font-medium text-foreground tabular-nums">
                {t.repos.selectedCount}:{" "}
                <strong className="font-mono">{selectedRepos.length}</strong>
              </span>
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  size="xs"
                  disabled={isReadOnly || draft.profiles.length === 0}
                  onClick={() => setSwitchTargets(selectedRepos)}
                >
                  <ArrowLeftRight className="h-3 w-3" />
                  {t.repos.batchSwitch}
                </Button>
                <Button
                  variant="outline"
                  size="xs"
                  disabled={
                    isReadOnly ||
                    !selectedRepos.some(
                      (r) => r.identitySource === "local_override" || r.localSshCommand,
                    )
                  }
                  onClick={() =>
                    setClearTargets(
                      selectedRepos.filter(
                        (r) => r.identitySource === "local_override" || r.localSshCommand,
                      ),
                    )
                  }
                >
                  <Eraser className="h-3 w-3" />
                  {t.repos.batchClear}
                </Button>
                <Button variant="ghost" size="xs" onClick={() => setSelected({})}>
                  {t.repos.clearSelection}
                </Button>
              </div>
            </div>
          )}

          {/* Repository List */}
          {scanning && repos.length === 0 ? (
            <Card className="px-6 py-12 text-center text-[12.5px] text-muted-foreground">
              <RefreshCw className="mx-auto mb-2 h-6 w-6 animate-spin text-blue-500" />
              {t.repos.scanning}
            </Card>
          ) : scanError && repos.length === 0 ? (
            <Card className="px-6 py-10 text-center space-y-3">
              <AlertCircle className="mx-auto h-6 w-6 text-red-500" />
              <div className="space-y-1">
                <p className="text-[13px] font-medium text-foreground">
                  {zh ? "扫描本地仓库失败" : "Failed to scan local repositories"}
                </p>
                <p className="mx-auto max-w-md text-[12px] text-muted-foreground break-words">
                  {scanError}
                </p>
              </div>
              <Button variant="outline" size="sm" onClick={() => void scanRepos()}>
                <RefreshCw className="h-3.5 w-3.5" />
                {zh ? "重试扫描" : "Retry Scan"}
              </Button>
            </Card>
          ) : filtered.length === 0 ? (
            <Card className="px-6 py-12 text-center space-y-3">
              <p className="text-[12.5px] text-muted-foreground">{t.repos.emptyFiltered}</p>
              <Button
                variant="outline"
                size="xs"
                onClick={() =>
                  setFilter({ mode: "all", profileId: "", keyId: "", rootDir: "", query: "" })
                }
              >
                {zh ? "清除筛选" : "Reset Filters"}
              </Button>
            </Card>
          ) : (
            <div className="space-y-2">
              {filtered.map((repo) => {
                const isOpen = Boolean(expanded[repo.path]);
                const isChecked = Boolean(selected[repo.path]);
                const primary = repo.remotes[0];
                const hasLocalOverride =
                  repo.identitySource === "local_override" || Boolean(repo.localSshCommand);

                const sourceBadge =
                  repo.identitySource === "rule" ? (
                    <Badge variant="success">{t.repos.sourceRule}</Badge>
                  ) : repo.identitySource === "local_override" ? (
                    <span className="inline-flex items-center gap-1">
                      <Badge variant="warning">{t.repos.sourceLocal}</Badge>
                      <InfoTip
                        content={
                          zh
                            ? "此项目内部的 .git/config 单独写死了提交姓名/邮箱（或 SSH 命令），优先级高于 SSHift，不会随账号规则自动同步。点右侧「恢复自动匹配」可安全移除并交回统一管理（不影响代码与远程仓库）。"
                            : "This repo sets user.name/email (or core.sshCommand) directly inside .git/config, overriding SSHift rules. Click \"Use Auto Rules\" to remove the override safely."
                        }
                      />
                    </span>
                  ) : repo.identitySource === "global" ? (
                    <Badge variant="default">{t.repos.sourceGlobal}</Badge>
                  ) : (
                    <Badge variant="destructive">{t.repos.sourceMissing}</Badge>
                  );

                return (
                  <Card
                    key={repo.path}
                    className={cn(
                      "overflow-hidden transition-colors",
                      isChecked && "border-foreground/45 ring-1 ring-foreground/12",
                      repo.sshIdentityMismatch && !isChecked && "border-amber-500/45",
                      repo.identitySource === "missing" && !isChecked && "border-red-500/35",
                    )}
                  >
                    <div className="flex flex-wrap items-start justify-between gap-3 px-3.5 py-3">
                      <div className="flex items-start gap-2.5 min-w-0 flex-1">
                        <input
                          type="checkbox"
                          className="mt-1 rounded accent-primary cursor-pointer"
                          aria-label={zh ? `选择仓库 ${repo.name}` : `Select repository ${repo.name}`}
                          checked={isChecked}
                          onChange={(e) =>
                            setSelected((prev) => ({
                              ...prev,
                              [repo.path]: e.target.checked,
                            }))
                          }
                        />
                        <button
                          type="button"
                          aria-expanded={isOpen}
                          aria-label={
                            isOpen
                              ? zh
                                ? `收起 ${repo.name} 详情`
                                : `Collapse ${repo.name} details`
                              : zh
                                ? `展开 ${repo.name} 详情`
                                : `Expand ${repo.name} details`
                          }
                          onClick={() =>
                            setExpanded((prev) => ({ ...prev, [repo.path]: !prev[repo.path] }))
                          }
                          className="mt-0.5 rounded p-0.5 text-muted-foreground hover:bg-accent hover:text-foreground cursor-pointer"
                        >
                          {isOpen ? (
                            <ChevronDown className="h-4 w-4" />
                          ) : (
                            <ChevronRight className="h-4 w-4" />
                          )}
                        </button>

                        <div className="min-w-0 flex-1 space-y-1">
                          {/* Title & Status Badges */}
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className="text-[13.5px] font-semibold leading-tight">
                              {repo.name}
                            </span>
                            {repo.matchedProfileName &&
                              (repo.matchedProfileId &&
                              draft.profiles.some((p) => p.id === repo.matchedProfileId) ? (
                                <button
                                  type="button"
                                  onClick={() => navigateToProfile(repo.matchedProfileId!)}
                                  title={
                                    zh ? "前往账号档案查看此账号" : "View profile in Profiles"
                                  }
                                  className="inline-flex items-center gap-1 rounded-full border border-border bg-muted/60 px-2 py-[1px] text-[10.5px] font-medium hover:border-foreground/35 hover:bg-accent cursor-pointer transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                                >
                                  <span
                                    className="h-2 w-2 rounded-full"
                                    style={{
                                      backgroundColor: repo.matchedProfileColor || "#64748b",
                                    }}
                                  />
                                  {repo.matchedProfileName}
                                </button>
                              ) : (
                                <span className="inline-flex items-center gap-1 rounded-full border border-border bg-muted/60 px-2 py-[1px] text-[10.5px] font-medium">
                                  <span
                                    className="h-2 w-2 rounded-full"
                                    style={{
                                      backgroundColor: repo.matchedProfileColor || "#64748b",
                                    }}
                                  />
                                  {repo.matchedProfileName}
                                </span>
                              ))}
                            {sourceBadge}
                            {repo.isWorktree && (
                              <Badge variant="outline">{t.repos.worktreeBadge}</Badge>
                            )}
                            {repo.hasConflict && (
                              <Badge variant="warning">
                                <AlertTriangle className="h-3 w-3" />
                                {t.repos.conflictBadge}
                              </Badge>
                            )}
                            {repo.sshIdentityMismatch && (
                              <Badge
                                variant="destructive"
                                title={repo.sshMismatchDetail ?? undefined}
                              >
                                <AlertCircle className="h-3 w-3" />
                                {t.repos.sshMismatchBadge}
                              </Badge>
                            )}
                          </div>

                          {/* Path & Effective Git Identity */}
                          <div className="flex flex-wrap items-center gap-x-3 gap-y-0.5 text-[11.5px] text-muted-foreground">
                            <span className="font-mono text-[11px] truncate max-w-full" title={repo.displayPath}>
                              {repo.displayPath}
                            </span>
                            {repo.effectiveEmail ? (
                              <span
                                className="text-foreground/85"
                                title={
                                  repo.emailOrigin
                                    ? `${t.repos.originLabel}: ${repo.emailOrigin}`
                                    : undefined
                                }
                              >
                                {repo.effectiveName} ·{" "}
                                <span className="font-mono text-[11px]">
                                  {repo.effectiveEmail}
                                </span>
                                {repo.emailOrigin && (
                                  <span className="ml-1.5 font-mono text-[10px] text-muted-foreground">
                                    ({repo.emailOrigin})
                                  </span>
                                )}
                              </span>
                            ) : (
                              <span className="text-red-600 dark:text-red-400 text-[11px]">
                                {t.repos.sourceMissing}
                              </span>
                            )}
                          </div>

                          {/* Primary Remote + Resolved SSH Key */}
                          <div className="flex flex-wrap items-center gap-x-3 gap-y-0.5 text-[11px] text-muted-foreground">
                            {primary ? (
                              <>
                                <span className="font-mono truncate max-w-[420px]">
                                  <span className="text-foreground/70">{primary.name}:</span>{" "}
                                  {primary.url}
                                </span>
                                {repo.remotes.length > 1 && (
                                  <button
                                    type="button"
                                    onClick={() =>
                                      setExpanded((prev) => ({
                                        ...prev,
                                        [repo.path]: !prev[repo.path],
                                      }))
                                    }
                                    className="rounded border border-border bg-muted/60 px-1.5 py-0 font-mono text-[10px] hover:border-foreground/30 cursor-pointer transition-colors"
                                  >
                                    +{repo.remotes.length - 1} {t.repos.remotesCount}
                                  </button>
                                )}
                                {primary.resolvedKeyId &&
                                  (keys.some((k) => k.id === primary.resolvedKeyId) ? (
                                    <button
                                      type="button"
                                      onClick={() => navigateToKey(primary.resolvedKeyId!)}
                                      title={
                                        zh ? "前往 SSH 密钥页查看此密钥" : "Inspect key in SSH Keys"
                                      }
                                      className="inline-flex items-center gap-1 rounded px-1 py-[0.5px] font-mono text-[10.5px] hover:bg-accent hover:text-foreground hover:underline underline-offset-2 cursor-pointer transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                                    >
                                      <KeyRound className="h-3 w-3" />
                                      {primary.resolvedKeyId}
                                    </button>
                                  ) : (
                                    <span className="inline-flex items-center gap-1 font-mono text-[10.5px]">
                                      <KeyRound className="h-3 w-3" />
                                      {primary.resolvedKeyId}
                                    </span>
                                  ))}
                              </>
                            ) : (
                              <span className="italic opacity-80">{t.repos.noRemotes}</span>
                            )}
                          </div>

                          {repo.sshIdentityMismatch && repo.sshMismatchDetail && (
                            <div className="text-[11px] text-red-600 dark:text-red-400 font-mono">
                              ⚠ {repo.sshMismatchDetail}
                            </div>
                          )}
                        </div>
                      </div>

                      {/* Quick Actions */}
                      <div className="flex flex-wrap items-center gap-1 shrink-0">
                        <Button
                          variant="outline"
                          size="xs"
                          disabled={isReadOnly || draft.profiles.length === 0}
                          onClick={() => setSwitchTargets([repo])}
                        >
                          <ArrowLeftRight className="h-3 w-3" />
                          {t.repos.switchAccount}
                        </Button>
                        {hasLocalOverride && (
                          <Button
                            variant="subtle"
                            size="xs"
                            disabled={isReadOnly}
                            onClick={() => setClearTargets([repo])}
                            title={
                              isReadOnly
                                ? zh
                                  ? "当前处于只读模式，请先切换防串号模式"
                                  : "Read-only mode active; switch guard mode first"
                                : zh
                                  ? "移除此项目 .git/config 内手动写死的身份配置，交回 SSHift 自动规则管理"
                                  : "Remove repo-local identity override and follow SSHift rules"
                            }
                          >
                            <Eraser className="h-3 w-3" />
                            {t.repos.clearOverride}
                          </Button>
                        )}
                        {isTauriRuntime() && (
                          <Button
                            variant="outline"
                            size="xs"
                            aria-haspopup="menu"
                            aria-expanded={openMenu?.repoPath === repo.path}
                            onClick={(e) => toggleOpenMenu(repo.path, e.currentTarget)}
                          >
                            <FolderOpen className="h-3 w-3" />
                            {zh ? "打开" : "Open"}
                            <ChevronDown
                              className={cn(
                                "h-3 w-3 text-muted-foreground transition-transform duration-120",
                                openMenu?.repoPath === repo.path && "rotate-180",
                              )}
                            />
                          </Button>
                        )}
                      </div>
                    </div>

                    {/* Expanded Multi-Remote & Origin Diagnostic View */}
                    {isOpen && (
                      <div className="border-t border-border bg-muted/25 px-4 py-3 space-y-2.5 text-[11.5px]">
                        {repo.hasConflict && (
                          <div className="flex items-center gap-2 rounded-md border border-amber-500/35 bg-amber-500/12 px-2.5 py-1.5 text-amber-800 dark:text-amber-300">
                            <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                            <span>
                              {t.rules.conflictWarn}（
                              {repo.conflictProfileIds
                                .map(
                                  (cid) =>
                                    draft.profiles.find((p) => p.id === cid)?.name ||
                                    (cid.startsWith("external:")
                                      ? zh
                                        ? "外部手工规则"
                                        : "External rule"
                                      : cid),
                                )
                                .join(" / ")}
                              ）
                            </span>
                          </div>
                        )}

                        {repo.winningRuleCondition && (
                          <div className="font-mono text-[11px] text-muted-foreground">
                            {t.rules.winner}:{" "}
                            <span className="text-foreground">{repo.winningRuleCondition}</span>
                          </div>
                        )}

                        {repo.localSshCommand && (
                          <div className="font-mono text-[11px] text-amber-700 dark:text-amber-300">
                            local core.sshCommand = {repo.localSshCommand}
                          </div>
                        )}

                        {repo.remotes.length > 0 && (
                          <div className="max-h-60 space-y-1.5 overflow-y-auto pr-1">
                            {repo.remotes.map((rm) => (
                              <div
                                key={rm.name}
                                className="rounded-md border border-border bg-card px-3 py-2 space-y-1"
                              >
                                <div className="flex flex-wrap items-center justify-between gap-2">
                                  <div className="flex flex-wrap items-center gap-1.5 font-mono text-[11px]">
                                    <Badge variant="outline" className="font-mono">
                                      {rm.name}
                                    </Badge>
                                    <Badge variant="default" className="font-mono uppercase text-[9.5px]">
                                      {rm.protocol}
                                    </Badge>
                                    <span className="break-all text-foreground">{rm.url}</span>
                                  </div>
                                  {rm.matchedProfileIds.length > 0 && (
                                    <div className="flex flex-wrap gap-1">
                                      {rm.matchedProfileIds.map((pid) => (
                                        <Badge
                                          key={pid}
                                          variant={
                                            rm.winnerProfileId === pid ? "success" : "warning"
                                          }
                                          className="text-[10px]"
                                        >
                                          {draft.profiles.find((p) => p.id === pid)?.name || pid}
                                        </Badge>
                                      ))}
                                    </div>
                                  )}
                                </div>
                                {rm.pushUrl && (
                                  <div className="font-mono text-[10.5px] text-muted-foreground">
                                    push: {rm.pushUrl}
                                  </div>
                                )}
                                {rm.resolvedHostname && (
                                  <div className="flex flex-wrap gap-x-3 gap-y-0.5 font-mono text-[10.5px] text-muted-foreground">
                                    <span>{t.repos.sshRouteLabel}:</span>
                                    <span>
                                      {rm.resolvedUser ? `${rm.resolvedUser}@` : ""}
                                      <strong className="text-foreground">
                                        {rm.resolvedHostname}
                                      </strong>
                                      {rm.resolvedPort && rm.resolvedPort !== 22
                                        ? `:${rm.resolvedPort}`
                                        : ""}
                                    </span>
                                    {rm.resolvedKeyPath && (
                                      <span className="break-all">
                                        Key:{" "}
                                        <strong className="text-foreground">
                                          {rm.resolvedKeyPath}
                                        </strong>
                                      </span>
                                    )}
                                    <span>
                                      IdentitiesOnly={rm.identitiesOnly ? "yes" : "no"}
                                    </span>
                                  </div>
                                )}
                              </div>
                            ))}
                          </div>
                        )}
                      </div>
                    )}
                  </Card>
                );
              })}

              {repos.length > filtered.length && (
                <div className="flex items-center justify-center gap-2 pt-2 text-[11.5px] text-muted-foreground">
                  <span>
                    {zh
                      ? `另有 ${repos.length - filtered.length} 个仓库因当前筛选未显示`
                      : `${repos.length - filtered.length} more repository(ies) hidden by current filter`}
                  </span>
                  <button
                    type="button"
                    onClick={() =>
                      setFilter({ mode: "all", profileId: "", keyId: "", rootDir: "", query: "" })
                    }
                    className="font-medium text-link hover:underline underline-offset-2 cursor-pointer"
                  >
                    {zh ? "查看全部" : "Show all"}
                  </button>
                </div>
              )}
            </div>
          )}
        </>
      )}

      {/* Switch Account Modal (single & batch) */}
      <RepoSwitchModal
        open={switchTargets.length > 0}
        repos={switchTargets}
        onClose={() => setSwitchTargets([])}
        onCompleted={() => setSelected({})}
      />

      {/* Clear Local Override Confirm Modal */}
      <Modal
        open={clearTargets.length > 0}
        onClose={clearing ? undefined : () => setClearTargets([])}
        title={t.repos.clearOverride}
        subtitle={`${clearTargets.length} ${t.repos.scannedSummary}`}
        badge={
          clearTargets.length > 1 ? (
            <Badge variant="warning">{t.diffModal.forcedTag}</Badge>
          ) : undefined
        }
        widthClass="max-w-lg"
        footer={
          <>
            <span />
            <div className="flex items-center gap-2">
              <Button
                variant="outline"
                size="sm"
                disabled={clearing}
                onClick={() => setClearTargets([])}
              >
                {t.common.cancel}
              </Button>
              <Button
                size="sm"
                disabled={clearing}
                onClick={() => void executeClearOverrides()}
              >
                <Eraser className="h-3.5 w-3.5" />
                {clearing ? t.common.loading : t.repos.applySwitch}
              </Button>
            </div>
          </>
        }
      >
        <div className="space-y-3 text-[12px]">
          <p className="text-muted-foreground">{t.repos.clearConfirmMsg}</p>
          <ul className="max-h-48 overflow-y-auto divide-y divide-border rounded-md border border-border bg-muted/25">
            {clearTargets.map((r) => (
              <li key={r.path} className="px-3 py-2 space-y-0.5">
                <div className="font-medium">{r.name}</div>
                <div className="font-mono text-[10.5px] text-muted-foreground">
                  {r.localName ?? ""} {r.localEmail ? `<${r.localEmail}>` : ""}{" "}
                  {r.localSshCommand ? `· sshCommand` : ""}
                </div>
              </li>
            ))}
          </ul>
        </div>
      </Modal>

      <PublishRepoModal open={publishOpen} onClose={() => setPublishOpen(false)} />

      {/* Portal menu for opening repository in Finder / Terminal / IDE */}
      {openMenu &&
        typeof document !== "undefined" &&
        createPortal(
          <div
            ref={openMenuElRef}
            role="menu"
            style={{
              right: openMenu.right,
              top: openMenu.top,
              transform: openMenu.above ? "translateY(-100%)" : "none",
            }}
            className="fixed z-[90] min-w-[172px] rounded-[9px] border border-border bg-popover p-1 text-[12px] text-popover-foreground surface-overlay"
          >
            {repoOpenMenuItems.map((item) => (
              <button
                key={item.target}
                type="button"
                role="menuitem"
                onClick={() => {
                  const path = openMenu.repoPath;
                  setOpenMenu(null);
                  void handleOpenExternal(path, item.target);
                }}
                className="flex w-full items-center gap-2 rounded-[6px] px-2.5 py-1.5 text-left hover:bg-accent cursor-pointer transition-colors"
              >
                {item.icon}
                <span>{item.label}</span>
              </button>
            ))}
          </div>,
          document.body,
        )}
    </div>
  );
}
