import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  Check,
  CheckCircle2,
  ChevronDown,
  Copy,
  ExternalLink,
  FileCode2,
  FileDiff as FileDiffIcon,
  FolderOpen,
  HardDrive,
  History,
  RotateCcw,
  ShieldCheck,
  Trash2,
  Undo2,
} from "lucide-react";
import { DiffViewer } from "@/components/DiffViewer";
import { OverflowChipList } from "@/components/OverflowList";
import {
  Badge,
  Button,
  Card,
  Modal,
  SegmentedControl,
  StatusDot,
  useTopOverlayEscape,
} from "@/components/ui";
import { api } from "@/lib/ipc";
import {
  cn,
  copyToClipboard,
  formatTime,
  isTauriRuntime,
  parseBackendError,
} from "@/lib/utils";
import { countDraftChanges, useAppStore, useI18n } from "@/stores/appStore";
import type {
  DiffPreview,
  FileDiff,
  InstalledEditor,
  RawConfigFileView,
  SnapshotMeta,
  SnapshotStorageInfo,
} from "@/types/models";

const PREFERRED_EDITOR_KEY = "sshift:preferred-config-editor";

let cachedConfigData: {
  preview: DiffPreview | null;
  rawFiles: RawConfigFileView[];
  snapshots: SnapshotMeta[];
  storageInfo: SnapshotStorageInfo | null;
  editors: InstalledEditor[] | null;
} = {
  preview: null,
  rawFiles: [],
  snapshots: [],
  storageInfo: null,
  editors: null,
};

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

function splitSegmentLines(content: string): string[] {
  const normalized = content.replace(/\r\n/g, "\n");
  const trimmed = normalized.endsWith("\n") ? normalized.slice(0, -1) : normalized;
  return trimmed.length === 0 ? [""] : trimmed.split("\n");
}

function isProfileSnippetFile(displayPath: string): boolean {
  return displayPath.replace(/\\/g, "/").includes(".gitconfig.d/");
}

function fileBasename(displayPath: string): string {
  const parts = displayPath.replace(/\\/g, "/").split("/");
  return parts[parts.length - 1] || displayPath;
}

export function ConfigDiffPage() {
  const { zh, t } = useI18n();
  const health = useAppStore((s) => s.health);
  const committed = useAppStore((s) => s.committedConfig);
  const draft = useAppStore((s) => s.draftConfig);
  const openDiffPreview = useAppStore((s) => s.openDiffPreview);
  const discardDraft = useAppStore((s) => s.discardDraft);
  const loadBootstrap = useAppStore((s) => s.loadBootstrap);
  const addToast = useAppStore((s) => s.addToast);
  const terminalOpen = useAppStore((s) => s.terminalOpen);
  const terminalCollapsed = useAppStore((s) => s.terminalCollapsed);
  const terminalHeight = useAppStore((s) => s.terminalHeight);

  const splitPaneHeightClass = !terminalOpen
    ? "min-h-[460px] lg:h-[calc(100vh-216px)]"
    : terminalCollapsed
      ? "min-h-[420px] lg:h-[calc(100vh-252px)]"
      : "min-h-[260px] lg:h-[var(--split-pane-h)]";
  const splitPaneStyle =
    terminalOpen && !terminalCollapsed
      ? ({
          "--split-pane-h": `max(240px, calc(100vh - ${terminalHeight + 250}px))`,
        } as React.CSSProperties)
      : undefined;

  const isReadOnly = committed.protectionMode === "read_only";
  const readOnlyTip = zh
    ? "当前处于只读模式，请先切换防串号模式"
    : "Read-only mode active; switch guard mode first";

  const pendingCount = countDraftChanges(committed, draft);
  const pendingConfigTab = useAppStore((s) => s.pendingConfigTab);
  const consumePendingConfigTab = useAppStore((s) => s.consumePendingConfigTab);
  const [tab, setTab] = useState<"viewer" | "snapshots" | "diff">(
    pendingConfigTab ?? (pendingCount > 0 ? "diff" : "viewer"),
  );

  useEffect(() => {
    if (!pendingConfigTab) return;
    const requested = consumePendingConfigTab();
    if (requested) setTab(requested);
  }, [pendingConfigTab, consumePendingConfigTab]);

  const [preview, setPreview] = useState<DiffPreview | null>(cachedConfigData.preview);
  const [rawFiles, setRawFiles] = useState<RawConfigFileView[]>(cachedConfigData.rawFiles);
  const [rawFilesError, setRawFilesError] = useState<string | null>(null);
  const [selectedFileId, setSelectedFileId] = useState<string>("ssh_config");
  const [viewerScope, setViewerScope] = useState<"all" | "managed">("all");
  const [snapshots, setSnapshots] = useState<SnapshotMeta[]>(cachedConfigData.snapshots);
  const [storageInfo, setStorageInfo] = useState<SnapshotStorageInfo | null>(
    cachedConfigData.storageInfo,
  );
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const copyTimerRef = useRef<number | null>(null);
  const refreshSeqRef = useRef(0);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  // Inline snapshot master-detail preview state (used on lg+ viewports)
  const [selectedSnapId, setSelectedSnapId] = useState<string | null>(
    cachedConfigData.snapshots[0]?.id ?? null,
  );
  const [inlineSnapDiffs, setInlineSnapDiffs] = useState<FileDiff[]>([]);
  const [inlineSnapLoading, setInlineSnapLoading] = useState(false);
  const [inlineSnapError, setInlineSnapError] = useState<string | null>(null);
  const snapDiffCacheRef = useRef(new Map<string, FileDiff[]>());
  const cacheGenRef = useRef(0);
  const snapPreviewSeqRef = useRef(0);
  const [cacheVersion, setCacheVersion] = useState(0);

  const clearSnapDiffCache = useCallback(() => {
    cacheGenRef.current++;
    snapDiffCacheRef.current.clear();
  }, []);

  const [editors, setEditors] = useState<InstalledEditor[]>(
    cachedConfigData.editors ?? [{ id: "default", name: "Default" }],
  );
  const [preferredEditor, setPreferredEditor] = useState<string>(() => {
    try {
      return localStorage.getItem(PREFERRED_EDITOR_KEY) || "default";
    } catch {
      return "default";
    }
  });
  const [editorMenuPos, setEditorMenuPos] = useState<{
    right: number;
    top: number;
    above: boolean;
  } | null>(null);
  const splitBtnRef = useRef<HTMLDivElement>(null);
  const menuElRef = useRef<HTMLDivElement>(null);

  const [rollbackSnap, setRollbackSnap] = useState<SnapshotMeta | null>(null);
  const [rollbackDiffs, setRollbackDiffs] = useState<FileDiff[]>([]);
  const [openingRollbackId, setOpeningRollbackId] = useState<string | null>(null);
  const [rollingBack, setRollingBack] = useState(false);

  const [confirmDeleteSnap, setConfirmDeleteSnap] = useState<SnapshotMeta | null>(null);
  const [deletingSnapId, setDeletingSnapId] = useState<string | null>(null);
  const [clearModalOpen, setClearModalOpen] = useState(false);
  const [clearingSnaps, setClearingSnaps] = useState(false);

  const refreshData = async () => {
    const seq = ++refreshSeqRef.current;
    const [pvRes, rawRes, snapsRes, infoRes] = await Promise.allSettled([
      api.previewApply(draft),
      api.getRawConfigFiles(),
      api.getSnapshots(),
      api.getSnapshotStorage(),
    ]);
    if (seq !== refreshSeqRef.current) return;

    if (pvRes.status === "fulfilled") {
      cachedConfigData.preview = pvRes.value;
      setPreview(pvRes.value);
    }
    if (rawRes.status === "fulfilled") {
      cachedConfigData.rawFiles = rawRes.value;
      setRawFiles(rawRes.value);
      setRawFilesError(null);
      setSelectedFileId((curr) =>
        rawRes.value.length > 0 && !rawRes.value.some((r) => r.id === curr)
          ? rawRes.value[0].id
          : curr,
      );
    } else {
      setRawFilesError(parseBackendError(rawRes.reason).message);
    }
    if (snapsRes.status === "fulfilled") {
      cachedConfigData.snapshots = snapsRes.value;
      setSnapshots(snapsRes.value);
      setSelectedSnapId((curr) =>
        snapsRes.value.some((s) => s.id === curr) ? curr : (snapsRes.value[0]?.id ?? null),
      );
    }
    if (infoRes.status === "fulfilled") {
      cachedConfigData.storageInfo = infoRes.value;
      setStorageInfo(infoRes.value);
    }

    clearSnapDiffCache();
    setCacheVersion((v) => v + 1);

    const firstRejected = [pvRes, rawRes, snapsRes, infoRes].find(
      (r): r is PromiseRejectedResult => r.status === "rejected",
    );
    if (firstRejected) {
      addToast("error", parseBackendError(firstRejected.reason).message);
    }
  };

  useEffect(() => {
    void refreshData();
  }, [draft, committed]);

  useEffect(() => {
    void api
      .listInstalledEditors()
      .then((list) => {
        if (list.length > 0) {
          cachedConfigData.editors = list;
          setEditors(list);
        }
      })
      .catch(() => {});
  }, []);

  const selectedSnap = useMemo(
    () => snapshots.find((s) => s.id === selectedSnapId) ?? snapshots[0] ?? null,
    [snapshots, selectedSnapId],
  );

  const loadSnapshotDiff = useCallback(async (snapId: string): Promise<FileDiff[]> => {
    const cached = snapDiffCacheRef.current.get(snapId);
    if (cached) return cached;
    const gen = cacheGenRef.current;
    const diffs = await api.previewSnapshotRollback(snapId);
    if (gen === cacheGenRef.current) {
      snapDiffCacheRef.current.set(snapId, diffs);
    }
    return diffs;
  }, []);

  useEffect(() => {
    if (tab !== "snapshots" || !selectedSnap) {
      setInlineSnapLoading(false);
      setInlineSnapError(null);
      return;
    }
    const targetId = selectedSnap.id;
    const cached = snapDiffCacheRef.current.get(targetId);
    if (cached) {
      setInlineSnapDiffs(cached);
      setInlineSnapLoading(false);
      setInlineSnapError(null);
      return;
    }
    const seq = ++snapPreviewSeqRef.current;
    setInlineSnapLoading(true);
    setInlineSnapError(null);
    void loadSnapshotDiff(targetId)
      .then((diffs) => {
        if (seq !== snapPreviewSeqRef.current) return;
        setInlineSnapDiffs(diffs);
      })
      .catch((err) => {
        if (seq !== snapPreviewSeqRef.current) return;
        setInlineSnapDiffs([]);
        setInlineSnapError(parseBackendError(err).message);
      })
      .finally(() => {
        if (seq === snapPreviewSeqRef.current) setInlineSnapLoading(false);
      });
  }, [tab, selectedSnap?.id, cacheVersion, loadSnapshotDiff]);

  const computeEditorMenuPos = () => {
    const rect = splitBtnRef.current?.getBoundingClientRect();
    if (!rect) return null;
    const spaceBelow = window.innerHeight - rect.bottom;
    const above = spaceBelow < 240 && rect.top > spaceBelow;
    return {
      right: Math.max(12, window.innerWidth - rect.right),
      top: above ? rect.top - 5 : rect.bottom + 5,
      above,
    };
  };

  const closeEditorMenu = useCallback(() => setEditorMenuPos(null), []);
  useTopOverlayEscape(editorMenuPos !== null, closeEditorMenu);

  useEffect(() => {
    if (!editorMenuPos) return;
    const onPointerDown = (e: MouseEvent) => {
      const target = e.target as Node;
      if (splitBtnRef.current?.contains(target) || menuElRef.current?.contains(target)) {
        return;
      }
      setEditorMenuPos(null);
    };
    const onReposition = () => {
      setEditorMenuPos(computeEditorMenuPos());
    };
    window.addEventListener("mousedown", onPointerDown);
    window.addEventListener("scroll", onReposition, true);
    window.addEventListener("resize", onReposition);
    return () => {
      window.removeEventListener("mousedown", onPointerDown);
      window.removeEventListener("scroll", onReposition, true);
      window.removeEventListener("resize", onReposition);
    };
  }, [editorMenuPos !== null]);

  const activeEditor = useMemo(
    () => editors.find((e) => e.id === preferredEditor) ?? editors[0],
    [editors, preferredEditor],
  );

  const editorDisplayName = (ed: InstalledEditor) =>
    ed.id === "default" ? (zh ? "系统默认文本编辑器" : "Default Text Editor") : ed.name;

  const openWithEditor = async (filePath: string, editorId: string) => {
    setEditorMenuPos(null);
    setPreferredEditor(editorId);
    try {
      localStorage.setItem(PREFERRED_EDITOR_KEY, editorId);
    } catch {
      // ignore storage errors
    }
    try {
      await api.openConfigFileExternal(filePath, false, editorId);
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    }
  };

  const revealFile = async (filePath: string) => {
    setEditorMenuPos(null);
    try {
      await api.openConfigFileExternal(filePath, true);
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    }
  };

  const handleOpenSnapshotsDir = async () => {
    try {
      await api.openSnapshotsDir();
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    }
  };

  const handleDeleteSnapshot = async (snap: SnapshotMeta) => {
    setDeletingSnapId(snap.id);
    try {
      await api.deleteSnapshotItem(snap.id);
      setConfirmDeleteSnap(null);
      await refreshData();
      addToast("success", zh ? `已删除快照「${snap.reason}」` : `Deleted snapshot "${snap.reason}"`);
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    } finally {
      setDeletingSnapId(null);
    }
  };

  const handleClearSnapshots = async (keepLatest: number) => {
    setClearingSnaps(true);
    try {
      const removed = await api.clearAllSnapshots(keepLatest);
      setClearModalOpen(false);
      await refreshData();
      addToast(
        "success",
        zh
          ? keepLatest > 0
            ? `已清理 ${removed} 条旧快照，保留最近 ${keepLatest} 条`
            : `已清空 ${removed} 条历史快照`
          : keepLatest > 0
            ? `Removed ${removed} old snapshot(s), kept latest ${keepLatest}`
            : `Cleared ${removed} snapshot(s)`,
      );
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    } finally {
      setClearingSnaps(false);
    }
  };

  const openRollbackModal = async (snap: SnapshotMeta, preloadedDiffs?: FileDiff[]) => {
    if (openingRollbackId) return;
    if (preloadedDiffs) {
      setRollbackDiffs(preloadedDiffs);
      setRollbackSnap(snap);
      return;
    }
    setOpeningRollbackId(snap.id);
    try {
      const diffs = await loadSnapshotDiff(snap.id);
      setRollbackDiffs(diffs);
      setRollbackSnap(snap);
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    } finally {
      setOpeningRollbackId(null);
    }
  };

  const confirmRollback = async () => {
    if (!rollbackSnap) return;
    const target = rollbackSnap;
    setRollingBack(true);
    try {
      await api.applySnapshotRollback(target.id);
      setRollbackSnap(null);
      clearSnapDiffCache();
      await loadBootstrap({ clearLastTests: true });
      addToast(
        "success",
        zh
          ? `已回滚至「${target.reason}」（已先自动备份当前配置）`
          : `Rolled back to "${target.reason}" (safety backup created)`,
      );
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    } finally {
      setRollingBack(false);
    }
  };

  const coreFiles = useMemo(
    () => rawFiles.filter((f) => !isProfileSnippetFile(f.displayPath)),
    [rawFiles],
  );
  const snippetFiles = useMemo(
    () => rawFiles.filter((f) => isProfileSnippetFile(f.displayPath)),
    [rawFiles],
  );
  const selectedFile = rawFiles.find((f) => f.id === selectedFileId) ?? rawFiles[0];

  const fileHasManaged = Boolean(selectedFile?.segments.some((s) => s.kind === "managed"));
  const fileHasExternal = Boolean(selectedFile?.segments.some((s) => s.kind === "external"));
  const canFilterManaged = Boolean(selectedFile?.exists && fileHasManaged && fileHasExternal);
  const effectiveViewerScope = canFilterManaged ? viewerScope : "all";

  const visibleSegments = useMemo(() => {
    if (!selectedFile) return [];
    const segs =
      effectiveViewerScope === "managed"
        ? selectedFile.segments.filter((s) => s.kind === "managed")
        : selectedFile.segments;
    return segs.map((seg) => ({
      ...seg,
      lines: splitSegmentLines(seg.content),
    }));
  }, [selectedFile, effectiveViewerScope]);

  const totalLineCount = useMemo(() => {
    if (!selectedFile || !selectedFile.exists || selectedFile.segments.length === 0) return 0;
    return selectedFile.segments.reduce((acc, s) => acc + splitSegmentLines(s.content).length, 0);
  }, [selectedFile]);

  const inlineSnapUnchanged =
    !inlineSnapLoading &&
    !inlineSnapError &&
    inlineSnapDiffs.every((d) => d.changeKind === "unchanged");

  const renderFileNavButton = (f: RawConfigFileView, compactName: boolean) => {
    const active = selectedFile?.id === f.id;
    return (
      <button
        key={f.id}
        type="button"
        title={f.displayPath}
        onClick={() => setSelectedFileId(f.id)}
        className={cn(
          "flex w-full items-center justify-between gap-2 rounded-[7px] px-2.5 py-2 text-left font-mono text-[11.5px] transition-colors cursor-pointer",
          active
            ? "bg-card text-foreground font-medium ring-1 ring-border/80 surface-control"
            : "text-muted-foreground hover:bg-accent/55 hover:text-foreground",
        )}
      >
        <span className="truncate">{compactName ? fileBasename(f.displayPath) : f.displayPath}</span>
        {!f.exists ? (
          <span className="font-sans text-[10px] text-muted-foreground/70 shrink-0">
            {zh ? "未生成" : "New"}
          </span>
        ) : f.hasManagedBlock ? (
          <span title={zh ? "包含 SSHift 托管区块" : "Contains SSHift managed block"} className="shrink-0">
            <StatusDot tone="success" />
          </span>
        ) : null}
      </button>
    );
  };

  return (
    <div className="space-y-5">
      {/* Page Header */}
      <div className="flex items-start justify-between gap-4">
        <div className="min-w-0 flex-1">
          <h1 className="text-[21px] font-semibold tracking-[-0.025em]">{t.config.title}</h1>
          <p className="mt-0.5 text-[12.5px] text-muted-foreground">{t.config.subtitle}</p>
        </div>
        {pendingCount > 0 && (
          <div className="flex shrink-0 items-center gap-2">
            <Button variant="outline" size="sm" onClick={() => void discardDraft()}>
              <Undo2 className="h-3.5 w-3.5" />
              {t.common.discard}
            </Button>
            <Button
              size="sm"
              disabled={isReadOnly}
              title={isReadOnly ? readOnlyTip : undefined}
              onClick={() =>
                void openDiffPreview({
                  reason: zh ? "应用暂存的草稿变更" : "Apply staged draft changes",
                  forced: false,
                })
              }
            >
              {t.common.confirmApply}
            </Button>
          </div>
        )}
      </div>

      {/* Reordered Tabs: Viewer -> Snapshots -> Pending Diff */}
      <SegmentedControl<"viewer" | "snapshots" | "diff">
        value={tab}
        onChange={setTab}
        options={[
          { value: "viewer", label: t.config.tabViewer, icon: FileCode2 },
          {
            value: "snapshots",
            label: t.config.tabSnapshots,
            icon: History,
            badge: snapshots.length > 0 ? snapshots.length : undefined,
          },
          {
            value: "diff",
            label: t.config.tabDiff,
            icon: FileDiffIcon,
            badge: preview && preview.totalChanged > 0 ? preview.totalChanged : undefined,
          },
        ]}
      />

      {/* Tab 1: Unified IDE Split Config Viewer */}
      {tab === "viewer" && (
        <Card
          style={splitPaneStyle}
          className={cn(
            "grid grid-cols-1 lg:grid-cols-[260px_minmax(0,1fr)] 2xl:grid-cols-[300px_minmax(0,1fr)] overflow-hidden",
            splitPaneHeightClass,
          )}
        >
          <aside className="flex flex-col min-h-0 max-h-[180px] lg:max-h-none border-b lg:border-b-0 lg:border-r border-border bg-muted/20">
            <div className="flex-1 overflow-y-auto p-2.5 space-y-3">
              {coreFiles.length > 0 && (
                <div className="space-y-0.5">
                  {snippetFiles.length > 0 && (
                    <div className="px-2.5 pb-1 text-[10.5px] font-medium text-muted-foreground/80">
                      {zh ? "核心配置" : "Core Files"}
                    </div>
                  )}
                  {coreFiles.map((f) => renderFileNavButton(f, false))}
                </div>
              )}

              {snippetFiles.length > 0 && (
                <div className="space-y-0.5">
                  <div
                    className="px-2.5 pb-1 text-[10.5px] font-medium text-muted-foreground/80"
                    title="~/.gitconfig.d/"
                  >
                    {zh ? "账号独立片段" : "Profile Snippets"}
                  </div>
                  {snippetFiles.map((f) => renderFileNavButton(f, true))}
                </div>
              )}

              {rawFiles.length === 0 && (
                <div className="px-3 py-8 text-center space-y-2 text-[11.5px] text-muted-foreground">
                  {rawFilesError ? (
                    <>
                      <p className="text-red-600 dark:text-red-400 break-words">{rawFilesError}</p>
                      <Button
                        variant="outline"
                        size="xs"
                        onClick={() => {
                          setRawFilesError(null);
                          void refreshData();
                        }}
                      >
                        {zh ? "重试" : "Retry"}
                      </Button>
                    </>
                  ) : (
                    <span>{zh ? "正在读取文件列表..." : "Loading files..."}</span>
                  )}
                </div>
              )}
            </div>
            <div className="flex items-center justify-between border-t border-border/60 px-3.5 py-2 text-[10.5px] text-muted-foreground">
              <span className="tabular-nums">
                {zh ? `共 ${rawFiles.length} 个文件` : `${rawFiles.length} file(s)`}
              </span>
              <span className="inline-flex items-center gap-1.5">
                <StatusDot tone="success" />
                {zh ? "含托管区" : "Managed"}
              </span>
            </div>
          </aside>

          <section className="flex flex-col min-w-0 min-h-0 bg-card">
            {selectedFile ? (
              <>
                <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border bg-muted/25 px-4 py-2.5 shrink-0">
                  <div className="flex items-center gap-2 min-w-0">
                    <span
                      className="font-mono text-[12px] font-semibold truncate"
                      title={selectedFile.displayPath}
                    >
                      {selectedFile.displayPath}
                    </span>
                    {selectedFile.exists && totalLineCount > 0 && (
                      <span className="font-mono text-[10.5px] text-muted-foreground tabular-nums shrink-0">
                        {zh ? `${totalLineCount} 行` : `${totalLineCount} lines`}
                      </span>
                    )}
                    {selectedFile.hasManagedBlock && (
                      <Badge variant="info">{t.common.managed}</Badge>
                    )}
                    {!selectedFile.exists && (
                      <Badge variant="outline">{t.config.fileNotCreated}</Badge>
                    )}
                  </div>

                  <div className="flex items-center gap-1.5 shrink-0">
                    {canFilterManaged && (
                      <div
                        role="tablist"
                        aria-label={zh ? "显示范围" : "Visible sections"}
                        className="inline-flex h-[24px] items-center rounded-[6px] border border-border bg-muted/50 p-[2px] text-[11px]"
                      >
                        {(["all", "managed"] as const).map((mode) => (
                          <button
                            key={mode}
                            type="button"
                            role="tab"
                            aria-selected={viewerScope === mode}
                            onClick={() => setViewerScope(mode)}
                            className={cn(
                              "h-full rounded-[4px] px-2 transition-colors cursor-pointer",
                              viewerScope === mode
                                ? "bg-card text-foreground font-medium shadow-2xs"
                                : "text-muted-foreground hover:text-foreground",
                            )}
                          >
                            {mode === "all"
                              ? zh
                                ? "全部"
                                : "All"
                              : zh
                                ? "仅托管区"
                                : "Managed"}
                          </button>
                        ))}
                      </div>
                    )}

                    {selectedFile.exists && (
                      <>
                        <Button
                          variant="ghost"
                          size="xs"
                          onClick={async () => {
                            const ok = await copyToClipboard(selectedFile.fullContent);
                            if (!ok) {
                              addToast("error", zh ? "复制失败，请重试" : "Failed to copy");
                              return;
                            }
                            const targetId = selectedFile.id;
                            setCopiedId(targetId);
                            if (copyTimerRef.current !== null) {
                              window.clearTimeout(copyTimerRef.current);
                            }
                            copyTimerRef.current = window.setTimeout(() => {
                              copyTimerRef.current = null;
                              setCopiedId((curr) => (curr === targetId ? null : curr));
                            }, 1500);
                          }}
                        >
                          {copiedId === selectedFile.id ? (
                            <Check className="h-3 w-3 text-emerald-500" />
                          ) : (
                            <Copy className="h-3 w-3" />
                          )}
                          {t.common.copy}
                        </Button>
                        {isTauriRuntime() && (
                          <div
                            ref={splitBtnRef}
                            className="inline-flex h-[24px] items-center overflow-hidden rounded-[6px] border border-border bg-card surface-control"
                          >
                            <button
                              type="button"
                              title={
                                zh
                                  ? `使用 ${editorDisplayName(activeEditor)} 打开`
                                  : `Open with ${editorDisplayName(activeEditor)}`
                              }
                              onClick={() => void openWithEditor(selectedFile.path, activeEditor.id)}
                              className="inline-flex h-full items-center gap-1 px-2 text-[11px] font-medium text-foreground hover:bg-accent/70 cursor-pointer transition-colors"
                            >
                              <ExternalLink className="h-3 w-3" />
                              <span>
                                {activeEditor.id === "default"
                                  ? t.common.openExternal
                                  : activeEditor.name}
                              </span>
                            </button>
                            <button
                              type="button"
                              aria-label={zh ? "选择已安装的编辑器" : "Choose installed editor"}
                              aria-haspopup="menu"
                              aria-expanded={editorMenuPos !== null}
                              onClick={() => {
                                if (editorMenuPos) {
                                  setEditorMenuPos(null);
                                  return;
                                }
                                setEditorMenuPos(computeEditorMenuPos());
                              }}
                              className="inline-flex h-full items-center border-l border-border px-1.5 text-muted-foreground hover:bg-accent/70 hover:text-foreground cursor-pointer transition-colors"
                            >
                              <ChevronDown
                                className={cn(
                                  "h-3 w-3 transition-transform duration-120",
                                  editorMenuPos && "rotate-180",
                                )}
                              />
                            </button>
                          </div>
                        )}
                      </>
                    )}
                  </div>
                </div>

                {!selectedFile.exists || visibleSegments.length === 0 ? (
                  <div className="flex flex-1 items-center justify-center px-5 py-14 text-center text-[12px] text-muted-foreground">
                    {t.config.fileNotCreated}
                  </div>
                ) : (
                  <div className="flex-1 overflow-auto divide-y divide-border/70">
                    {visibleSegments.map((seg, idx) => (
                      <div
                        key={`${seg.kind}-${seg.startLine}-${idx}`}
                        className={cn(
                          seg.kind === "managed"
                            ? "border-l-[2.5px] border-l-emerald-500/80 bg-emerald-500/[0.025]"
                            : "border-l-[2.5px] border-l-transparent",
                        )}
                      >
                        <div className="flex items-center justify-between border-b border-border/40 bg-muted/20 px-3.5 py-1 text-[10.5px] font-medium text-muted-foreground">
                          <span
                            className={cn(
                              seg.kind === "managed" && "text-emerald-700 dark:text-emerald-400",
                            )}
                          >
                            {seg.kind === "managed" ? t.config.managedArea : t.config.externalArea}
                          </span>
                          <span className="font-mono tabular-nums opacity-75">
                            L{seg.startLine}
                            {seg.lines.length > 1 ? `–L${seg.startLine + seg.lines.length - 1}` : ""}
                          </span>
                        </div>
                        <div className="overflow-x-auto py-1.5">
                          <table className="w-full border-collapse font-mono text-[11.5px] leading-[1.65]">
                            <tbody>
                              {seg.lines.map((line, lineIdx) => (
                                <tr key={lineIdx} className="hover:bg-foreground/[0.025]">
                                  <td className="w-[1%] select-none whitespace-nowrap border-r border-border/35 pl-3.5 pr-3 text-right align-top tabular-nums text-[10.5px] text-muted-foreground/45">
                                    {seg.startLine + lineIdx}
                                  </td>
                                  <td className="whitespace-pre pl-3.5 pr-4 align-top text-foreground/90">
                                    {line.length > 0 ? line : " "}
                                  </td>
                                </tr>
                              ))}
                            </tbody>
                          </table>
                        </div>
                      </div>
                    ))}
                  </div>
                )}
              </>
            ) : (
              <div className="flex flex-1 flex-col items-center justify-center gap-2.5 px-6 py-12 text-center text-[12px] text-muted-foreground">
                {rawFilesError ? (
                  <>
                    <p className="max-w-md text-red-600 dark:text-red-400 break-words">
                      {rawFilesError}
                    </p>
                    <Button
                      variant="outline"
                      size="xs"
                      onClick={() => {
                        setRawFilesError(null);
                        void refreshData();
                      }}
                    >
                      {zh ? "重试" : "Retry"}
                    </Button>
                  </>
                ) : (
                  <span>{zh ? "正在读取配置文件..." : "Loading config files..."}</span>
                )}
              </div>
            )}
          </section>
        </Card>
      )}

      {/* Tab 2: Snapshots Master-Detail Split Pane (lg+) with Modal Preview on narrow screens */}
      {tab === "snapshots" &&
        (snapshots.length === 0 ? (
          <Card className="empty-grid px-6 py-16 text-center space-y-3">
            <History className="mx-auto h-8 w-8 text-muted-foreground/45" />
            <p className="text-[12.5px] text-muted-foreground">{t.config.snapshotsEmpty}</p>
            <div className="flex flex-wrap items-center justify-center gap-3 text-[11px] text-muted-foreground">
              <span className="inline-flex items-center gap-1 text-emerald-700 dark:text-emerald-400">
                <ShieldCheck className="h-3.5 w-3.5" />
                {zh ? "仅备份纯文本配置，不含私钥" : "Configs only · no private keys"}
              </span>
              {isTauriRuntime() && storageInfo && (
                <Button variant="outline" size="xs" onClick={() => void handleOpenSnapshotsDir()}>
                  <FolderOpen className="h-3 w-3" />
                  {zh ? "打开目录" : "Open Folder"}
                </Button>
              )}
            </div>
          </Card>
        ) : (
          <Card
            style={splitPaneStyle}
            className={cn(
              "grid grid-cols-1 lg:grid-cols-[330px_minmax(0,1fr)] 2xl:grid-cols-[390px_minmax(0,1fr)] overflow-hidden",
              splitPaneHeightClass,
            )}
          >
            {/* Left timeline column */}
            <aside className="flex flex-col min-h-0 max-h-[180px] lg:max-h-none border-b lg:border-b-0 lg:border-r border-border bg-muted/20">
              <div className="flex items-center justify-between gap-2 border-b border-border/70 px-3.5 py-2.5 shrink-0">
                <div
                  className="flex items-center gap-1.5 min-w-0 text-[11px] text-muted-foreground"
                  title={storageInfo?.displayPath}
                >
                  <HardDrive className="h-3.5 w-3.5 shrink-0" />
                  <span className="truncate font-medium text-foreground/85 tabular-nums">
                    {storageInfo
                      ? `${storageInfo.count}/${storageInfo.maxCount} · ${formatBytes(storageInfo.totalBytes)}`
                      : `${snapshots.length}/50`}
                  </span>
                </div>
                <div className="flex shrink-0 items-center gap-1">
                  {isTauriRuntime() && (
                    <Button
                      variant="ghost"
                      size="xs"
                      onClick={() => void handleOpenSnapshotsDir()}
                      title={storageInfo?.displayPath}
                    >
                      <FolderOpen className="h-3 w-3" />
                      {zh ? "目录" : "Folder"}
                    </Button>
                  )}
                  <Button
                    variant="ghost"
                    size="xs"
                    disabled={isReadOnly}
                    title={isReadOnly ? readOnlyTip : zh ? "清理历史快照缓存" : "Clean up cache"}
                    className="text-muted-foreground enabled:hover:text-destructive"
                    onClick={() => setClearModalOpen(true)}
                  >
                    <Trash2 className="h-3 w-3" />
                    {zh ? "清理" : "Clean"}
                  </Button>
                </div>
              </div>

              <div className="flex-1 overflow-y-auto divide-y divide-border/60">
                {snapshots.map((snap, idx) => {
                  const active = selectedSnap?.id === snap.id;
                  return (
                    <div
                      key={snap.id}
                      role="button"
                      tabIndex={0}
                      title={`${snap.reason}\n${formatTime(snap.createdAt, zh)}\nID: ${snap.id}`}
                      onClick={() => setSelectedSnapId(snap.id)}
                      onKeyDown={(e) => {
                        if (e.target !== e.currentTarget) return;
                        if (e.key === "Enter" || e.key === " ") {
                          e.preventDefault();
                          setSelectedSnapId(snap.id);
                        }
                      }}
                      className={cn(
                        "flex items-start justify-between gap-2 px-3.5 py-3 text-left transition-colors cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring",
                        active
                          ? "bg-card shadow-[inset_2.5px_0_0_var(--primary)]"
                          : "hover:bg-accent/45",
                      )}
                    >
                      <div className="min-w-0 flex-1 space-y-1">
                        <div className="flex items-center gap-1.5 min-w-0">
                          <span
                            className={cn(
                              "text-[12px] truncate",
                              active ? "font-semibold text-foreground" : "font-medium text-foreground/85",
                            )}
                          >
                            {snap.reason}
                          </span>
                          {idx === 0 && (
                            <Badge variant="outline" className="text-[9.5px] shrink-0">
                              {zh ? "最新" : "Latest"}
                            </Badge>
                          )}
                        </div>
                        <div className="flex items-center gap-1.5 text-[11px] text-muted-foreground tabular-nums">
                          <span className="truncate">{formatTime(snap.createdAt, zh)}</span>
                          <span className="opacity-50">·</span>
                          <span className="shrink-0">
                            {snap.files.length} {t.config.snapshotFiles}
                          </span>
                        </div>
                      </div>

                      {/* Mobile / narrow viewport quick actions (inline pane is hidden below lg) */}
                      <div className="flex lg:hidden shrink-0 items-center gap-1 pt-0.5">
                        <Button
                          variant="outline"
                          size="xs"
                          disabled={openingRollbackId === snap.id}
                          onClick={(e) => {
                            e.stopPropagation();
                            void openRollbackModal(snap);
                          }}
                        >
                          {openingRollbackId === snap.id ? "..." : t.config.previewRollback}
                        </Button>
                        <Button
                          variant="ghost"
                          size="icon-sm"
                          disabled={isReadOnly || deletingSnapId === snap.id}
                          aria-label={zh ? `删除快照 ${snap.reason}` : `Delete snapshot ${snap.reason}`}
                          title={isReadOnly ? readOnlyTip : zh ? "删除此快照" : "Delete snapshot"}
                          onClick={(e) => {
                            e.stopPropagation();
                            setConfirmDeleteSnap(snap);
                          }}
                          className="text-muted-foreground enabled:hover:text-destructive"
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </Button>
                      </div>
                    </div>
                  );
                })}
              </div>

              <div
                className="flex items-center gap-1.5 border-t border-border/60 px-3.5 py-2 text-[10.5px] text-emerald-700 dark:text-emerald-400 shrink-0"
                title={storageInfo?.displayPath}
              >
                <ShieldCheck className="h-3 w-3 shrink-0" />
                <span className="truncate">
                  {zh ? "仅备份纯文本配置，不含私钥" : "Configs only · no private keys"}
                </span>
              </div>
            </aside>

            {/* Right inline rollback diff preview pane */}
            <section className="hidden lg:flex flex-col min-w-0 min-h-0 bg-card">
              {selectedSnap && (
                <>
                  <div className="border-b border-border bg-muted/25 px-4 py-3 space-y-2 shrink-0">
                    <div className="flex items-start justify-between gap-3">
                      <div className="min-w-0 flex-1">
                        <h3 className="text-[13px] font-semibold truncate">{selectedSnap.reason}</h3>
                        <p
                          className="mt-0.5 text-[11px] text-muted-foreground tabular-nums"
                          title={`ID: ${selectedSnap.id}`}
                        >
                          {formatTime(selectedSnap.createdAt, zh)}
                          {zh
                            ? " · 对比当前磁盘文件与该快照的差异"
                            : " · Diff between current files and this snapshot"}
                        </p>
                      </div>
                      <div className="flex shrink-0 items-center gap-1.5">
                        <Button
                          variant="ghost"
                          size="xs"
                          disabled={isReadOnly || deletingSnapId === selectedSnap.id}
                          title={isReadOnly ? readOnlyTip : zh ? "删除此快照" : "Delete snapshot"}
                          className="text-muted-foreground enabled:hover:text-destructive"
                          onClick={() => setConfirmDeleteSnap(selectedSnap)}
                        >
                          <Trash2 className="h-3 w-3" />
                          {t.common.delete}
                        </Button>
                        <Button
                          variant="outline"
                          size="xs"
                          disabled={
                            isReadOnly ||
                            inlineSnapLoading ||
                            Boolean(inlineSnapError) ||
                            inlineSnapUnchanged
                          }
                          title={
                            isReadOnly
                              ? readOnlyTip
                              : inlineSnapError
                                ? inlineSnapError
                                : inlineSnapUnchanged
                                  ? zh
                                    ? "当前文件与该快照内容完全一致，无需回滚"
                                    : "Files already match this snapshot"
                                  : undefined
                          }
                          onClick={() => {
                            if (!inlineSnapError) {
                              void openRollbackModal(selectedSnap, inlineSnapDiffs);
                            }
                          }}
                        >
                          <RotateCcw className="h-3 w-3" />
                          {zh ? "回滚到此版本" : "Rollback Here"}
                        </Button>
                      </div>
                    </div>
                    <div className="flex flex-wrap items-center gap-1">
                      <OverflowChipList
                        items={selectedSnap.files}
                        maxVisible={6}
                        getHiddenLabel={(f) => f.displayPath}
                        renderItem={(f) => (
                          <span
                            key={f.relativeName}
                            className="rounded border border-border/70 bg-card px-1.5 py-[1px] font-mono text-[10px] text-muted-foreground"
                          >
                            {f.displayPath}
                            {!f.existed ? (zh ? "（新建）" : " (new)") : ""}
                          </span>
                        )}
                      />
                    </div>
                  </div>

                  <div className="flex-1 overflow-auto min-h-0 p-4">
                    {inlineSnapLoading ? (
                      <div className="flex h-full items-center justify-center text-[12px] text-muted-foreground">
                        {zh ? "正在计算差异..." : "Computing diff..."}
                      </div>
                    ) : inlineSnapError ? (
                      <div className="flex items-start justify-between gap-3 rounded-lg border border-red-500/30 bg-red-500/[0.06] px-4 py-3 text-[12px] text-red-600 dark:text-red-400">
                        <span className="break-words">{inlineSnapError}</span>
                        <Button
                          variant="outline"
                          size="xs"
                          className="shrink-0"
                          onClick={() => setCacheVersion((v) => v + 1)}
                        >
                          {zh ? "重试" : "Retry"}
                        </Button>
                      </div>
                    ) : inlineSnapUnchanged ? (
                      <div className="flex h-full flex-col items-center justify-center gap-2 text-center text-[12px] text-muted-foreground">
                        <CheckCircle2 className="h-6 w-6 text-emerald-500/80" />
                        <span>
                          {zh
                            ? "当前生效配置与该快照完全一致，无需回滚"
                            : "Active configs already match this snapshot"}
                        </span>
                      </div>
                    ) : (
                      <DiffViewer files={inlineSnapDiffs} />
                    )}
                  </div>
                </>
              )}
            </section>
          </Card>
        ))}

      {/* Tab 3: Pending Diff */}
      {tab === "diff" && <DiffViewer files={preview?.files ?? []} />}

      {/* Portal dropdown for detected installed editors */}
      {editorMenuPos &&
        selectedFile &&
        typeof document !== "undefined" &&
        createPortal(
          <div
            ref={menuElRef}
            role="menu"
            style={{
              right: editorMenuPos.right,
              top: editorMenuPos.top,
              transform: editorMenuPos.above ? "translateY(-100%)" : "none",
            }}
            className="fixed z-[90] max-h-[280px] min-w-[196px] overflow-y-auto rounded-[9px] border border-border bg-popover p-1 text-[12px] text-popover-foreground surface-overlay"
          >
            <div className="px-2 py-1 text-[10.5px] font-medium text-muted-foreground">
              {zh
                ? `已检测到 ${editors.length - 1} 个编辑器`
                : `${editors.length - 1} editor(s) detected`}
            </div>
            {editors.map((ed) => {
              const selected = ed.id === activeEditor.id;
              return (
                <button
                  key={ed.id}
                  type="button"
                  role="menuitem"
                  onClick={() => void openWithEditor(selectedFile.path, ed.id)}
                  className="flex w-full items-center justify-between gap-2 rounded-[6px] px-2 py-1.5 text-left hover:bg-accent cursor-pointer transition-colors"
                >
                  <span className={cn("truncate", selected && "font-medium")}>
                    {editorDisplayName(ed)}
                  </span>
                  {selected && <Check className="h-3.5 w-3.5 shrink-0 text-foreground" />}
                </button>
              );
            })}
            <div className="my-1 h-px bg-border" />
            <button
              type="button"
              role="menuitem"
              onClick={() => void revealFile(selectedFile.path)}
              className="flex w-full items-center gap-2 rounded-[6px] px-2 py-1.5 text-left text-muted-foreground hover:bg-accent hover:text-foreground cursor-pointer transition-colors"
            >
              <FolderOpen className="h-3.5 w-3.5 shrink-0" />
              <span>
                {health?.os === "macos"
                  ? zh
                    ? "在访达中显示"
                    : "Reveal in Finder"
                  : zh
                    ? "在资源管理器中显示"
                    : "Reveal in Explorer"}
              </span>
            </button>
          </div>,
          document.body,
        )}

      {/* Clean up snapshot cache confirmation modal */}
      <Modal
        open={clearModalOpen}
        onClose={clearingSnaps ? undefined : () => setClearModalOpen(false)}
        title={zh ? "清理历史快照缓存" : "Clean Up Snapshot Cache"}
        subtitle={
          storageInfo
            ? `${storageInfo.count} ${zh ? "条快照" : "snapshot(s)"} · ${formatBytes(storageInfo.totalBytes)}`
            : undefined
        }
        widthClass="max-w-md"
        footer={
          <>
            <Button
              variant="ghost"
              size="sm"
              disabled={clearingSnaps}
              onClick={() => setClearModalOpen(false)}
            >
              {t.common.cancel}
            </Button>
            <div className="flex items-center gap-2">
              {snapshots.length > 5 && (
                <Button
                  variant="outline"
                  size="sm"
                  disabled={clearingSnaps}
                  onClick={() => void handleClearSnapshots(5)}
                >
                  {zh ? "保留最近 5 条" : "Keep Latest 5"}
                </Button>
              )}
              <Button
                variant="destructive"
                size="sm"
                disabled={clearingSnaps}
                onClick={() => void handleClearSnapshots(0)}
              >
                <Trash2 className="h-3.5 w-3.5" />
                {clearingSnaps ? t.common.loading : zh ? "清空全部" : "Delete All"}
              </Button>
            </div>
          </>
        }
      >
        <p className="text-[12.5px] leading-relaxed text-muted-foreground">
          {zh
            ? "删除快照不会影响你当前正在生效的 ~/.ssh/config、~/.gitconfig 和 SSH 密钥，仅清除用于回滚的历史备份文件。系统平时也会自动只保留最近 50 条。"
            : "Deleting snapshots does not affect your active ~/.ssh/config, ~/.gitconfig, or SSH keys — it only removes backup copies used for rollback. SSHift also auto-prunes beyond 50 snapshots."}
        </p>
      </Modal>

      {/* Rollback Diff Confirmation Modal */}
      <Modal
        open={Boolean(rollbackSnap)}
        onClose={rollingBack ? undefined : () => setRollbackSnap(null)}
        title={t.config.confirmRollback}
        subtitle={
          rollbackSnap
            ? `${rollbackSnap.reason} (${formatTime(rollbackSnap.createdAt, zh)})`
            : undefined
        }
        badge={<Badge variant="warning">{t.diffModal.forcedTag}</Badge>}
        widthClass="max-w-4xl"
        footer={
          <>
            <span className="text-[11.5px] text-muted-foreground">{t.config.rollbackNote}</span>
            <div className="flex items-center gap-2 shrink-0">
              <Button
                variant="outline"
                size="sm"
                disabled={rollingBack}
                onClick={() => setRollbackSnap(null)}
              >
                {t.common.cancel}
              </Button>
              <Button
                variant="destructive"
                size="sm"
                disabled={
                  isReadOnly ||
                  rollingBack ||
                  rollbackDiffs.every((d) => d.changeKind === "unchanged")
                }
                title={
                  isReadOnly
                    ? readOnlyTip
                    : rollbackDiffs.every((d) => d.changeKind === "unchanged")
                      ? zh
                        ? "当前文件与该快照内容完全一致，无需回滚"
                        : "Files already match this snapshot"
                      : undefined
                }
                onClick={() => void confirmRollback()}
              >
                <RotateCcw className="h-3.5 w-3.5" />
                {rollingBack ? t.common.loading : t.config.confirmRollback}
              </Button>
            </div>
          </>
        }
      >
        <DiffViewer files={rollbackDiffs} />
      </Modal>

      {/* Single Snapshot Delete Confirmation Modal */}
      <Modal
        open={Boolean(confirmDeleteSnap)}
        onClose={deletingSnapId ? undefined : () => setConfirmDeleteSnap(null)}
        title={zh ? "确认删除此历史快照" : "Delete Snapshot"}
        subtitle={
          confirmDeleteSnap
            ? `${formatTime(confirmDeleteSnap.createdAt, zh)} · ${confirmDeleteSnap.id}`
            : undefined
        }
        widthClass="max-w-md"
        footer={
          <>
            <span />
            <div className="flex items-center gap-2">
              <Button
                variant="outline"
                size="sm"
                disabled={Boolean(deletingSnapId)}
                onClick={() => setConfirmDeleteSnap(null)}
              >
                {t.common.cancel}
              </Button>
              <Button
                variant="destructive"
                size="sm"
                disabled={Boolean(deletingSnapId) || !confirmDeleteSnap}
                onClick={() => {
                  if (confirmDeleteSnap) void handleDeleteSnapshot(confirmDeleteSnap);
                }}
              >
                <Trash2 className="h-3.5 w-3.5" />
                {deletingSnapId ? t.common.loading : t.common.delete}
              </Button>
            </div>
          </>
        }
      >
        <p className="text-[12.5px] leading-relaxed text-muted-foreground">
          {zh
            ? `确定永久删除快照「${confirmDeleteSnap?.reason || confirmDeleteSnap?.id}」吗？删除后无法恢复（不会影响你当前生效的 Git/SSH 配置）。`
            : `Permanently delete snapshot "${confirmDeleteSnap?.reason || confirmDeleteSnap?.id}"? This cannot be undone, and does not affect active Git/SSH configs.`}
        </p>
      </Modal>
    </div>
  );
}
