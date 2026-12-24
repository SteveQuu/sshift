import { useEffect, useMemo, useRef, useState } from "react";
import {
  ChevronDown,
  ChevronUp,
  Copy,
  Loader2,
  Maximize2,
  Minimize2,
  RefreshCw,
  Terminal,
  Trash2,
  Wrench,
  X,
} from "lucide-react";
import { Button } from "@/components/ui";
import { cn, copyToClipboard, isEndpointSynced } from "@/lib/utils";
import { useAppStore, useI18n, type TestTerminalEntry } from "@/stores/appStore";
import type { SshTestResult } from "@/types/models";

function extractBannerPreview(result: SshTestResult | null): string {
  if (!result) return "";
  const raw = (result.rawOutput || "").trim();
  if (raw) {
    const line = raw
      .split(/\r?\n/)
      .map((l) => l.trim())
      .find(
        (l) =>
          l.length > 0 &&
          !l.startsWith("Warning: Permanently added") &&
          !l.startsWith("OpenSSH_") &&
          !l.startsWith("debug1:") &&
          !l.startsWith("debug2:") &&
          !l.startsWith("debug3:"),
      );
    if (line) return line;
  }
  return result.summary || "";
}

function renderOutputLines(raw: string, fallbackSummary: string, verbose: boolean) {
  const text = raw.trim() || fallbackSummary.trim();
  if (!text) return null;
  return text.split(/\r?\n/).map((line, i) => {
    const trimmed = line.trim();
    const isDebug =
      verbose &&
      (trimmed.startsWith("debug1:") ||
        trimmed.startsWith("debug2:") ||
        trimmed.startsWith("debug3:") ||
        trimmed.startsWith("OpenSSH_"));
    const isErrorLine =
      /permission denied|host key verification failed|connection refused|timed out|could not resolve|bad permissions/i.test(
        trimmed,
      );
    const isAuthSuccess =
      /successfully authenticated|welcome to gitlab|authenticated via ssh key|authentication succeeded/i.test(
        trimmed,
      );
    return (
      <div
        key={i}
        className={cn(
          "whitespace-pre-wrap break-words",
          isErrorLine
            ? "text-red-300"
            : isAuthSuccess
              ? "text-emerald-300"
              : isDebug
                ? "text-terminal-muted"
                : "text-terminal-fg",
        )}
      >
        {line || " "}
      </div>
    );
  });
}

function formatEntryCopyText(entry: TestTerminalEntry, zh: boolean): string {
  const lines = [`$ ${entry.command}`];
  if (entry.result) {
    const body = entry.result.rawOutput.trim() || entry.result.summary.trim();
    if (body) lines.push(body);
    const keyPart = entry.keyPath
      ? `${entry.keyPath}${entry.keyAlgorithm ? ` (${entry.keyAlgorithm})` : ""}`
      : zh
        ? "系统默认"
        : "System default";
    const exitPart =
      entry.result.exitCode !== null && entry.result.exitCode !== undefined
        ? ` · exit ${entry.result.exitCode}`
        : "";
    lines.push(
      zh
        ? `[SSHift] 账号: ${entry.profileName} · 密钥: ${keyPart} · 延迟 ${entry.result.latencyMs}ms${exitPart}`
        : `[SSHift] Profile: ${entry.profileName} · Key: ${keyPart} · Latency ${entry.result.latencyMs}ms${exitPart}`,
    );
  }
  return lines.join("\n");
}

/**
 * Global Flex bottom dock live SSH connection test terminal.
 * Mounted below `<main className="flex-1 overflow-y-auto">` so it NEVER overlaps cards.
 * Occupies 0px when closed and opens automatically when running or inspecting any SSH test.
 */
export function SshTestTerminal() {
  const { zh } = useI18n();
  const testLogs = useAppStore((s) => s.testLogs);
  const committedConfig = useAppStore((s) => s.committedConfig);
  const draftConfig = useAppStore((s) => s.draftConfig);
  const terminalOpen = useAppStore((s) => s.terminalOpen);
  const terminalCollapsed = useAppStore((s) => s.terminalCollapsed);
  const terminalExpandedHeight = useAppStore((s) => s.terminalExpandedHeight);
  const terminalHeight = useAppStore((s) => s.terminalHeight);
  const activeTerminalTab = useAppStore((s) => s.activeTerminalTab);
  const testingAll = useAppStore((s) => s.testingAll);
  const testEndpoint = useAppStore((s) => s.testEndpoint);
  const testAllEndpoints = useAppStore((s) => s.testAllEndpoints);
  const setActiveTerminalTab = useAppStore((s) => s.setActiveTerminalTab);
  const setTerminalCollapsed = useAppStore((s) => s.setTerminalCollapsed);
  const setTerminalHeight = useAppStore((s) => s.setTerminalHeight);
  const toggleTerminalExpandedHeight = useAppStore((s) => s.toggleTerminalExpandedHeight);
  const hideTestTerminal = useAppStore((s) => s.hideTestTerminal);
  const clearTestLogs = useAppStore((s) => s.clearTestLogs);
  const addToast = useAppStore((s) => s.addToast);

  const outputRef = useRef<HTMLDivElement>(null);
  const resizeCleanupRef = useRef<(() => void) | null>(null);
  const [resizing, setResizing] = useState(false);
  const [dragHeight, setDragHeight] = useState<number | null>(null);

  useEffect(() => {
    if (!terminalOpen || testLogs.length === 0) {
      resizeCleanupRef.current?.();
      setResizing(false);
      setDragHeight(null);
    }
  }, [terminalOpen, testLogs.length]);

  useEffect(() => {
    return () => {
      resizeCleanupRef.current?.();
    };
  }, []);

  const stats = useMemo(() => {
    let running = 0;
    let ok = 0;
    let fail = 0;
    for (const e of testLogs) {
      if (e.status === "running") running++;
      else if (e.status === "success") ok++;
      else fail++;
    }
    return { total: testLogs.length, running, ok, fail, done: ok + fail };
  }, [testLogs]);

  const profileCounts = useMemo(() => {
    const map = new Map<string, number>();
    for (const e of testLogs) {
      map.set(e.profileId, (map.get(e.profileId) ?? 0) + 1);
    }
    return map;
  }, [testLogs]);

  const showBatchSwitcher = testLogs.length >= 2;
  const activeEntry =
    activeTerminalTab === "all" && showBatchSwitcher
      ? null
      : testLogs.find((e) => e.key === activeTerminalTab) ?? testLogs[testLogs.length - 1] ?? null;

  // Auto-scroll output box to newest line when streaming or verbose output finishes
  const scrollSignal = activeEntry
    ? `${activeEntry.key}:${activeEntry.status}:${activeEntry.result?.rawOutput.length ?? 0}:${activeEntry.result?.summary.length ?? 0}`
    : `batch:${stats.done}/${stats.total}`;
  useEffect(() => {
    if (!terminalOpen || terminalCollapsed) return;
    const el = outputRef.current;
    if (!el) return;
    el.scrollTop = el.scrollHeight;
  }, [terminalOpen, terminalCollapsed, scrollSignal]);

  if (!terminalOpen || testLogs.length === 0) return null;

  const isBatchView = activeEntry === null;
  const effectiveHeight = dragHeight ?? terminalHeight;

  const handleResizePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!e.isPrimary || e.button !== 0) return;
    e.preventDefault();
    resizeCleanupRef.current?.();
    const startY = e.clientY;
    const startHeight = terminalCollapsed ? 156 : terminalHeight;
    if (terminalCollapsed) setTerminalCollapsed(false);
    setResizing(true);
    setDragHeight(startHeight);

    let latestHeight = startHeight;
    const maxAllowed = () => Math.max(140, Math.min(440, Math.floor(window.innerHeight * 0.55)));

    const onMove = (ev: PointerEvent) => {
      const delta = startY - ev.clientY;
      latestHeight = Math.max(96, Math.min(maxAllowed(), Math.round(startHeight + delta)));
      setDragHeight(latestHeight);
    };
    const cleanup = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
      if (resizeCleanupRef.current === cleanup) {
        resizeCleanupRef.current = null;
      }
    };
    const onUp = () => {
      cleanup();
      setResizing(false);
      setDragHeight(null);
      setTerminalHeight(latestHeight);
    };
    resizeCleanupRef.current = cleanup;
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  };

  const singleBatchProfileId = profileCounts.size === 1 ? testLogs[0]?.profileId ?? null : null;
  const enabledCommittedProfiles = committedConfig.profiles.filter((p) => p.enabled);
  const singleBatchProfile = singleBatchProfileId
    ? enabledCommittedProfiles.find((p) => p.id === singleBatchProfileId) ?? null
    : null;
  const isSingleProfileSubset =
    Boolean(singleBatchProfileId) && enabledCommittedProfiles.length > 1;
  const batchBusy = testingAll || stats.running > 0;
  const batchRetestDisabled = batchBusy || (isSingleProfileSubset && !singleBatchProfile);

  const activeCommittedProfile = activeEntry
    ? committedConfig.profiles.find((p) => p.id === activeEntry.profileId) ?? null
    : null;
  const activeCommittedEp = activeEntry
    ? activeCommittedProfile?.endpoints.find((e) => e.id === activeEntry.endpointId) ?? null
    : null;
  const activeDraftProfile = activeEntry
    ? draftConfig.profiles.find((p) => p.id === activeEntry.profileId) ?? null
    : null;
  const activeDraftEp = activeEntry
    ? activeDraftProfile?.endpoints.find((e) => e.id === activeEntry.endpointId) ?? null
    : null;
  const activeEntrySynced = Boolean(
    activeCommittedProfile &&
      activeCommittedProfile.enabled &&
      activeCommittedEp &&
      activeDraftProfile &&
      activeDraftEp &&
      isEndpointSynced(committedConfig.profiles, activeDraftProfile, activeDraftEp),
  );
  const activeRetryDisabled =
    !activeEntry || activeEntry.status === "running" || testingAll || !activeEntrySynced;
  const activeRetryDisabledTip = !activeEntry
    ? undefined
    : !activeCommittedProfile || !activeCommittedEp
      ? zh
        ? "该端点已不存在于已应用的配置中"
        : "Endpoint no longer exists in applied config"
      : !activeCommittedProfile.enabled
        ? zh
          ? "账号已停用，启用并应用后可测试"
          : "Profile is disabled"
        : !activeEntrySynced
          ? zh
            ? "该端点存在未应用的草稿变更，请先应用后再测试"
            : "Apply pending draft changes before re-testing"
          : testingAll
            ? zh
              ? "正在批量测试全部连接，请稍候"
              : "Testing all endpoints..."
            : undefined;

  const handleRetestBatch = () => {
    if (batchRetestDisabled) return;
    if (isSingleProfileSubset && singleBatchProfile) {
      const targets = singleBatchProfile.endpoints
        .map((ep) => ({
          ep,
          target: ep.isDefaultHost
            ? ep.hostname.trim()
            : ep.aliases.map((a) => a.trim()).find(Boolean) || ep.hostname.trim(),
        }))
        .filter((x) => Boolean(x.target));
      if (targets.length === 0) return;
      targets.forEach(({ ep, target }, idx) => {
        void testEndpoint(singleBatchProfile.id, ep.id, target, {
          openTerminal: true,
          focusTab: targets.length === 1 || idx === 0,
          replaceLogs: idx === 0,
        });
      });
      if (targets.length > 1) {
        setActiveTerminalTab("all");
      }
      return;
    }
    void testAllEndpoints();
  };

  const handleCopyOutput = async () => {
    const text = isBatchView
      ? [
          zh
            ? `$ ssh -T（批量测试 · ${testLogs.length} 个端点）`
            : `$ ssh -T (batch · ${testLogs.length} ${testLogs.length === 1 ? "endpoint" : "endpoints"})`,
          ...testLogs.map((e) => {
            const mark = e.status === "success" ? "✓" : e.status === "error" ? "✗" : "...";
            const preview =
              e.status === "running"
                ? zh
                  ? "测试中..."
                  : "Testing..."
                : extractBannerPreview(e.result);
            const meta =
              e.result != null
                ? `${e.keyPath || (zh ? "默认密钥" : "default")} · ${e.result.latencyMs}ms${e.result.exitCode !== null ? ` · exit ${e.result.exitCode}` : ""}`
                : "";
            return `${mark} ${e.targetHost} (${e.profileName}) — ${preview}${meta ? ` [${meta}]` : ""}`;
          }),
        ].join("\n")
      : formatEntryCopyText(activeEntry, zh);
    const copied = await copyToClipboard(text);
    addToast(
      copied ? "success" : "error",
      copied
        ? zh
          ? "已复制终端测试输出"
          : "Copied terminal test output"
        : zh
          ? "复制失败"
          : "Copy failed",
    );
  };

  return (
    <section
      aria-label={zh ? "实时连接测试终端" : "Live SSH Test Terminal"}
      className="relative shrink-0 border-t border-border bg-card/95"
    >
      {/* 4px Top Drag-Resize Handle */}
      <div
        role="separator"
        aria-orientation="horizontal"
        aria-label={zh ? "拖拽调整终端高度" : "Drag to resize terminal height"}
        title={zh ? "上下拖拽调整高度，双击切换紧凑/展开" : "Drag vertically to resize, double-click to toggle"}
        onPointerDown={handleResizePointerDown}
        onDoubleClick={toggleTerminalExpandedHeight}
        className={cn(
          "group absolute -top-[2px] inset-x-0 z-10 flex h-[6px] cursor-ns-resize items-center justify-center touch-none",
          resizing && "bg-accent-brand/15",
        )}
      >
        <span
          className={cn(
            "h-[2px] w-10 rounded-full transition-colors",
            resizing
              ? "bg-accent-brand"
              : "bg-transparent group-hover:bg-accent-brand/60",
          )}
        />
      </div>

      {/* Compact Header Bar */}
      <div className="flex h-9 items-center justify-between gap-2 px-4">
        <button
          type="button"
          onClick={() => setTerminalCollapsed(!terminalCollapsed)}
          className="flex min-w-0 items-center gap-2 rounded px-1 -ml-1 py-0.5 text-left cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        >
          <Terminal className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
          <span className="text-[12px] font-semibold tracking-[-0.01em] text-foreground truncate">
            {zh ? "实时连接测试终端" : "Live SSH Test Terminal"}
          </span>

          {/* Status Pill */}
          {isBatchView ? (
            stats.running > 0 ? (
              <span className="inline-flex items-center gap-1 rounded-full border border-sky-500/30 bg-sky-500/12 px-2 py-[1px] font-mono text-[10.5px] font-medium text-sky-700 dark:text-sky-300">
                <Loader2 className="h-2.5 w-2.5 animate-spin" />
                {zh ? `测试中 ${stats.done}/${stats.total}` : `Testing ${stats.done}/${stats.total}`}
              </span>
            ) : stats.fail === 0 ? (
              <span className="inline-flex items-center rounded-full border border-emerald-500/30 bg-emerald-500/15 px-2 py-[1px] font-mono text-[10.5px] font-medium text-emerald-700 dark:text-emerald-300">
                {zh ? `全部通过 ${stats.ok}/${stats.total}` : `All passed ${stats.ok}/${stats.total}`}
              </span>
            ) : (
              <span className="inline-flex items-center rounded-full border border-red-500/30 bg-red-500/12 px-2 py-[1px] font-mono text-[10.5px] font-medium text-red-700 dark:text-red-300">
                {zh
                  ? `成功 ${stats.ok} · 失败 ${stats.fail}`
                  : `${stats.ok} OK · ${stats.fail} Failed`}
              </span>
            )
          ) : activeEntry.status === "running" ? (
            <span className="inline-flex items-center gap-1 rounded-full border border-sky-500/30 bg-sky-500/12 px-2 py-[1px] font-mono text-[10.5px] font-medium text-sky-700 dark:text-sky-300">
              <Loader2 className="h-2.5 w-2.5 animate-spin" />
              {activeEntry.verbose
                ? zh
                  ? "-v 诊断中..."
                  : "Running -v..."
                : zh
                  ? "连接中..."
                  : "Connecting..."}
            </span>
          ) : activeEntry.status === "success" ? (
            <span className="inline-flex items-center rounded-full border border-emerald-500/30 bg-emerald-500/15 px-2 py-[1px] font-mono text-[10.5px] font-medium text-emerald-700 dark:text-emerald-300">
              {zh ? "认证成功" : "Authenticated"}
              {activeEntry.result?.exitCode !== null && activeEntry.result?.exitCode !== undefined
                ? ` · exit ${activeEntry.result.exitCode}`
                : ""}
            </span>
          ) : (
            <span className="inline-flex items-center rounded-full border border-red-500/30 bg-red-500/12 px-2 py-[1px] font-mono text-[10.5px] font-medium text-red-700 dark:text-red-300">
              {zh ? "连接失败" : "Failed"}
              {activeEntry.result?.exitCode !== null && activeEntry.result?.exitCode !== undefined
                ? ` · exit ${activeEntry.result.exitCode}`
                : ""}
            </span>
          )}

          {terminalCollapsed && activeEntry && (
            <span className="hidden sm:inline truncate font-mono text-[11px] text-muted-foreground">
              {activeEntry.targetHost}
              {activeEntry.result ? ` · ${activeEntry.result.latencyMs}ms` : ""}
            </span>
          )}
        </button>

        {/* Actions */}
        <div className="flex shrink-0 items-center gap-1">
          {isBatchView ? (
            <Button
              variant="ghost"
              size="xs"
              disabled={batchRetestDisabled}
              onClick={handleRetestBatch}
              title={
                isSingleProfileSubset && singleBatchProfile
                  ? zh
                    ? `重新测试「${singleBatchProfile.name}」的全部端点`
                    : `Re-test all endpoints for ${singleBatchProfile.name}`
                  : zh
                    ? "重新测试全部已启用连接"
                    : "Re-test all enabled endpoints"
              }
            >
              <RefreshCw className={cn("h-3 w-3", batchBusy && "animate-spin")} />
              <span className="hidden sm:inline">
                {isSingleProfileSubset
                  ? zh
                    ? "重测此账号"
                    : "Re-test Profile"
                  : zh
                    ? "全部重测"
                    : "Re-test All"}
              </span>
            </Button>
          ) : (
            <>
              <Button
                variant="ghost"
                size="xs"
                disabled={activeRetryDisabled}
                onClick={() =>
                  void testEndpoint(
                    activeEntry.profileId,
                    activeEntry.endpointId,
                    activeEntry.targetHost,
                    { verbose: false, replaceLogs: false },
                  )
                }
                title={activeRetryDisabledTip ?? (zh ? "重新执行 ssh -T 测试" : "Re-run ssh -T")}
              >
                <RefreshCw
                  className={cn("h-3 w-3", activeEntry.status === "running" && "animate-spin")}
                />
                <span className="hidden sm:inline">{zh ? "重测" : "Retry"}</span>
              </Button>
              <Button
                variant={activeEntry.status === "error" ? "subtle" : "ghost"}
                size="xs"
                disabled={activeRetryDisabled}
                onClick={() =>
                  void testEndpoint(
                    activeEntry.profileId,
                    activeEntry.endpointId,
                    activeEntry.targetHost,
                    { verbose: true, replaceLogs: false },
                  )
                }
                title={
                  activeRetryDisabledTip ??
                  (zh
                    ? "执行 ssh -Tv 输出完整握手与密钥尝试过程（排查 Permission denied）"
                    : "Run ssh -Tv to inspect full handshake & offered keys")
                }
              >
                <Wrench className="h-3 w-3" />
                <span>{zh ? "-v 诊断" : "-v Debug"}</span>
              </Button>
            </>
          )}

          <Button
            variant="ghost"
            size="icon-sm"
            onClick={() => void handleCopyOutput()}
            title={zh ? "复制终端输出" : "Copy output"}
            aria-label={zh ? "复制终端输出" : "Copy output"}
          >
            <Copy className="h-3.5 w-3.5" />
          </Button>

          {!terminalCollapsed && (
            <Button
              variant="ghost"
              size="icon-sm"
              onClick={toggleTerminalExpandedHeight}
              title={
                terminalExpandedHeight
                  ? zh
                    ? "恢复紧凑高度"
                    : "Compact height"
                  : zh
                    ? "增高终端区域"
                    : "Expand height"
              }
              aria-label={zh ? "切换终端高度" : "Toggle terminal height"}
            >
              {terminalExpandedHeight ? (
                <Minimize2 className="h-3.5 w-3.5" />
              ) : (
                <Maximize2 className="h-3.5 w-3.5" />
              )}
            </Button>
          )}

          <Button
            variant="ghost"
            size="icon-sm"
            onClick={() => setTerminalCollapsed(!terminalCollapsed)}
            title={terminalCollapsed ? (zh ? "展开" : "Expand") : zh ? "折叠" : "Collapse"}
            aria-label={
              terminalCollapsed
                ? zh
                  ? "展开终端"
                  : "Expand terminal"
                : zh
                  ? "折叠终端"
                  : "Collapse terminal"
            }
          >
            {terminalCollapsed ? (
              <ChevronUp className="h-3.5 w-3.5" />
            ) : (
              <ChevronDown className="h-3.5 w-3.5" />
            )}
          </Button>

          <Button
            variant="ghost"
            size="icon-sm"
            onClick={clearTestLogs}
            className="text-muted-foreground enabled:hover:text-destructive"
            title={zh ? "清空本次测试记录" : "Clear session logs"}
            aria-label={zh ? "清空本次测试记录" : "Clear session logs"}
          >
            <Trash2 className="h-3.5 w-3.5" />
          </Button>

          <Button
            variant="ghost"
            size="icon-sm"
            onClick={hideTestTerminal}
            title={zh ? "隐藏终端面板（保留日志，可从顶栏重新打开）" : "Hide panel (keeps logs — reopen anytime from topbar)"}
            aria-label={zh ? "隐藏终端面板" : "Hide terminal panel"}
          >
            <X className="h-3.5 w-3.5" />
          </Button>
        </div>
      </div>

      {/* Body */}
      {!terminalCollapsed && (
        <div className="px-4 pb-3 space-y-2">
          {/* Multi-entry Chip Switcher (hidden when testing a single endpoint) */}
          {showBatchSwitcher && (
            <div className="flex items-center gap-1.5 overflow-x-auto pb-0.5">
              <button
                type="button"
                onClick={() => setActiveTerminalTab("all")}
                className={cn(
                  "inline-flex shrink-0 items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[11px] font-medium transition-colors cursor-pointer",
                  isBatchView
                    ? "border-foreground/30 bg-foreground text-background"
                    : "border-border bg-muted/50 text-muted-foreground hover:text-foreground",
                )}
              >
                <span>{zh ? "全部汇总" : "Summary"}</span>
                <span className="font-mono text-[10px] opacity-80">{stats.total}</span>
              </button>
              {testLogs.map((entry) => {
                const selected = !isBatchView && activeEntry?.key === entry.key;
                const multiForProfile = (profileCounts.get(entry.profileId) ?? 0) > 1;
                const chipName = multiForProfile
                  ? `${entry.profileName} · ${entry.targetHost}`
                  : entry.profileName;
                return (
                  <button
                    key={entry.key}
                    type="button"
                    onClick={() => setActiveTerminalTab(entry.key)}
                    className={cn(
                      "inline-flex shrink-0 items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[11px] transition-colors cursor-pointer",
                      selected
                        ? "border-foreground/30 bg-foreground text-background font-medium"
                        : entry.status === "error"
                          ? "border-red-500/35 bg-red-500/[0.08] text-red-700 dark:text-red-300 hover:bg-red-500/[0.14]"
                          : "border-border bg-muted/50 text-muted-foreground hover:text-foreground",
                    )}
                    title={`${entry.profileName} · ${entry.targetHost}`}
                  >
                    <span
                      className={cn(
                        "h-1.5 w-1.5 shrink-0 rounded-full",
                        entry.status === "running"
                          ? "bg-sky-400 animate-pulse"
                          : entry.status === "success"
                            ? "bg-emerald-500"
                            : "bg-red-500",
                      )}
                    />
                    <span className="max-w-[160px] truncate">{chipName}</span>
                    <span className="font-mono text-[10px] opacity-80">
                      {entry.status === "running"
                        ? "..."
                        : entry.status === "success"
                          ? `${entry.result?.latencyMs ?? 0}ms`
                          : zh
                            ? "失败"
                            : "Fail"}
                    </span>
                  </button>
                );
              })}
            </div>
          )}

          {/* Unified Carbon Dark Terminal Output Box */}
          <div
            ref={outputRef}
            style={{ maxHeight: `min(${effectiveHeight}px, 52vh)` }}
            className="rounded-[9px] border border-black/15 dark:border-white/10 bg-terminal-bg px-3.5 py-2.5 font-mono text-[11.5px] leading-[1.6] text-terminal-fg overflow-y-auto select-text"
          >
            {isBatchView ? (
              <div className="space-y-1">
                <div className="text-terminal-muted">
                  <span className="text-emerald-400/90">$</span>{" "}
                  <span className="text-terminal-fg">
                    {zh
                      ? `ssh -T（批量测试 · ${stats.total} 个端点）`
                      : `ssh -T (batch · ${stats.total} ${stats.total === 1 ? "endpoint" : "endpoints"})`}
                  </span>
                </div>
                {testLogs.map((entry) => {
                  const preview =
                    entry.status === "running"
                      ? zh
                        ? "正在连接握手..."
                        : "Connecting..."
                      : extractBannerPreview(entry.result);
                  return (
                    <div
                      key={entry.key}
                      role="button"
                      tabIndex={0}
                      onClick={() => setActiveTerminalTab(entry.key)}
                      onKeyDown={(ev) => {
                        if (ev.target !== ev.currentTarget) return;
                        if (ev.key === "Enter" || ev.key === " ") {
                          ev.preventDefault();
                          setActiveTerminalTab(entry.key);
                        }
                      }}
                      className={cn(
                        "group flex items-start justify-between gap-3 rounded-[5px] px-1.5 py-1 transition-colors cursor-pointer hover:bg-white/[0.06] focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-white/40",
                        entry.status === "error" && "bg-red-500/[0.08]",
                      )}
                    >
                      <div className="flex min-w-0 flex-1 items-start gap-2">
                        <span className="mt-[2px] shrink-0">
                          {entry.status === "running" ? (
                            <Loader2 className="h-3 w-3 animate-spin text-sky-400" />
                          ) : entry.status === "success" ? (
                            <span className="text-emerald-400">✓</span>
                          ) : (
                            <span className="text-red-400">✗</span>
                          )}
                        </span>
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-baseline gap-x-2">
                            <span className="font-semibold text-terminal-fg">{entry.targetHost}</span>
                            <span className="text-[10.5px] text-terminal-muted">
                              ({entry.profileName})
                            </span>
                            <span
                              className={cn(
                                "truncate",
                                entry.status === "error"
                                  ? "text-red-300"
                                  : entry.status === "running"
                                    ? "text-sky-300/90"
                                    : "text-terminal-fg/85",
                              )}
                            >
                              {preview}
                            </span>
                          </div>
                          {entry.keyPath && (
                            <div className="text-[10.5px] text-terminal-muted">
                              {entry.keyPath}
                              {entry.keyAlgorithm ? ` (${entry.keyAlgorithm})` : ""}
                              {entry.result
                                ? ` · ${entry.result.latencyMs}ms${entry.result.exitCode !== null ? ` · exit ${entry.result.exitCode}` : ""}`
                                : ""}
                            </div>
                          )}
                        </div>
                      </div>
                      <div className="flex shrink-0 items-center gap-1.5 pt-0.5">
                        {entry.status === "error" && (
                          <button
                            type="button"
                            onClick={(ev) => {
                              ev.stopPropagation();
                              void testEndpoint(
                                entry.profileId,
                                entry.endpointId,
                                entry.targetHost,
                                { verbose: true, replaceLogs: false },
                              );
                            }}
                            className="rounded border border-red-400/35 bg-red-500/15 px-1.5 py-[1px] text-[10px] text-red-200 hover:bg-red-500/25 cursor-pointer"
                          >
                            {zh ? "-v 诊断" : "-v Debug"}
                          </button>
                        )}
                        <span className="text-[10px] text-terminal-muted opacity-45 group-hover:opacity-100 group-focus-visible:opacity-100 transition-opacity">
                          {zh ? "查看" : "View"} →
                        </span>
                      </div>
                    </div>
                  );
                })}
              </div>
            ) : (
              <div className="space-y-1">
                <div>
                  <span className="text-emerald-400/90">$</span>{" "}
                  <span className="text-terminal-fg">{activeEntry.command}</span>
                </div>
                {activeEntry.status === "running" ? (
                  <div className="flex items-center gap-2 text-sky-300/90">
                    <Loader2 className="h-3 w-3 animate-spin" />
                    <span>
                      {zh
                        ? `正在连接 ${activeEntry.targetHost} 并验证 SSH 密钥...`
                        : `Connecting to ${activeEntry.targetHost} and verifying SSH key...`}
                    </span>
                  </div>
                ) : (
                  <>
                    {activeEntry.result &&
                      renderOutputLines(
                        activeEntry.result.rawOutput,
                        activeEntry.result.summary,
                        activeEntry.verbose,
                      )}
                    {activeEntry.result && (
                      <div className="pt-0.5 text-[11px] text-terminal-muted">
                        [SSHift]{" "}
                        {zh ? "账号: " : "Profile: "}
                        {activeEntry.profileName}
                        {activeEntry.result.authenticatedUser
                          ? ` (@${activeEntry.result.authenticatedUser})`
                          : ""}
                        {" · "}
                        {zh ? "密钥: " : "Key: "}
                        {activeEntry.keyPath || (zh ? "系统默认" : "System default")}
                        {activeEntry.keyAlgorithm ? ` (${activeEntry.keyAlgorithm})` : ""}
                        {" · "}
                        {zh ? `延迟 ${activeEntry.result.latencyMs}ms` : `${activeEntry.result.latencyMs}ms`}
                      </div>
                    )}
                  </>
                )}
              </div>
            )}
          </div>
        </div>
      )}
    </section>
  );
}

/**
 * Compact dark SSH test terminal reused inside the SSH Hosts Drawer.
 */
export function InlineSshHostTerminal({
  hostName,
  alias,
  keyPath,
  keyAlgorithm,
  running,
  verbose,
  result,
  onRetry,
  onVerboseDebug,
  onClose,
}: {
  hostName: string;
  alias: string;
  keyPath: string;
  keyAlgorithm: string | null;
  running: boolean;
  verbose: boolean;
  result: SshTestResult | null;
  onRetry: () => void;
  onVerboseDebug: () => void;
  onClose: () => void;
}) {
  const { zh } = useI18n();
  const addToast = useAppStore((s) => s.addToast);
  const [expanded, setExpanded] = useState(false);
  const outRef = useRef<HTMLDivElement>(null);
  const command = running
    ? `ssh ${verbose ? "-Tv" : "-T"} ${alias} true`
    : result?.command || `ssh ${verbose ? "-Tv" : "-T"} ${alias} true`;

  useEffect(() => {
    const el = outRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [running, result?.rawOutput, result?.summary, expanded]);

  const handleCopy = async () => {
    const lines = [`$ ${command}`];
    if (result) {
      const body = result.rawOutput.trim() || result.summary.trim();
      if (body) lines.push(body);
      lines.push(
        `[SSHift] ${hostName} · ${keyPath || (zh ? "系统默认密钥" : "Default key")}${keyAlgorithm ? ` (${keyAlgorithm})` : ""} · ${result.latencyMs}ms`,
      );
    }
    const ok = await copyToClipboard(lines.join("\n"));
    addToast(ok ? "success" : "error", ok ? (zh ? "已复制终端输出" : "Copied") : zh ? "复制失败" : "Copy failed");
  };

  return (
    <div className="shrink-0 border-t border-border bg-card/95 px-4 py-2.5 space-y-2">
      <div className="flex items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-2">
          <Terminal className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
          <span className="truncate text-[11.5px] font-semibold text-foreground">
            {hostName}
          </span>
          {running ? (
            <span className="inline-flex items-center gap-1 rounded-full border border-sky-500/30 bg-sky-500/12 px-2 py-[1px] font-mono text-[10px] text-sky-700 dark:text-sky-300">
              <Loader2 className="h-2.5 w-2.5 animate-spin" />
              {zh ? "测试中..." : "Testing..."}
            </span>
          ) : result?.success ? (
            <span className="inline-flex items-center rounded-full border border-emerald-500/30 bg-emerald-500/15 px-2 py-[1px] font-mono text-[10px] text-emerald-700 dark:text-emerald-300">
              {zh ? "握手成功" : "Connected"}
              {result.exitCode !== null && result.exitCode !== undefined
                ? ` · exit ${result.exitCode}`
                : ""}
            </span>
          ) : result ? (
            <span className="inline-flex items-center rounded-full border border-red-500/30 bg-red-500/12 px-2 py-[1px] font-mono text-[10px] text-red-700 dark:text-red-300">
              {zh ? "连接失败" : "Failed"}
              {result.exitCode !== null && result.exitCode !== undefined
                ? ` · exit ${result.exitCode}`
                : ""}
            </span>
          ) : null}
        </div>
        <div className="flex shrink-0 items-center gap-1">
          <Button variant="ghost" size="xs" disabled={running} onClick={onRetry}>
            <RefreshCw className={cn("h-3 w-3", running && "animate-spin")} />
            {zh ? "重测" : "Retry"}
          </Button>
          <Button
            variant={result && !result.success ? "subtle" : "ghost"}
            size="xs"
            disabled={running}
            onClick={onVerboseDebug}
            title={zh ? "使用 ssh -Tv 查看详细握手日志" : "Run ssh -Tv for verbose handshake logs"}
          >
            <Wrench className="h-3 w-3" />
            {zh ? "-v 诊断" : "-v"}
          </Button>
          <Button
            variant="ghost"
            size="icon-sm"
            onClick={() => void handleCopy()}
            title={zh ? "复制输出" : "Copy"}
            aria-label={zh ? "复制输出" : "Copy output"}
          >
            <Copy className="h-3 w-3" />
          </Button>
          <Button
            variant="ghost"
            size="icon-sm"
            onClick={() => setExpanded((v) => !v)}
            title={expanded ? (zh ? "恢复紧凑高度" : "Compact height") : zh ? "增高日志区域" : "Expand height"}
            aria-label={zh ? "切换日志区域高度" : "Toggle log height"}
          >
            {expanded ? <Minimize2 className="h-3 w-3" /> : <Maximize2 className="h-3 w-3" />}
          </Button>
          <Button
            variant="ghost"
            size="icon-sm"
            onClick={onClose}
            title={zh ? "关闭" : "Close"}
            aria-label={zh ? "关闭测试终端" : "Close test terminal"}
          >
            <X className="h-3 w-3" />
          </Button>
        </div>
      </div>

      <div
        ref={outRef}
        className={cn(
          "overflow-y-auto rounded-[8px] border border-black/15 dark:border-white/10 bg-terminal-bg px-3 py-2 font-mono text-[11px] leading-[1.55] text-terminal-fg select-text space-y-1 transition-[max-height] duration-150",
          expanded ? "max-h-[min(340px,46vh)]" : "max-h-[150px]",
        )}
      >
        <div>
          <span className="text-emerald-400/90">$</span>{" "}
          <span className="text-terminal-fg">{command}</span>
        </div>
        {running ? (
          <div className="flex items-center gap-2 text-sky-300/90">
            <Loader2 className="h-3 w-3 animate-spin" />
            <span>
              {zh ? `正在与 ${alias} 进行 SSH 握手测试...` : `Testing SSH handshake with ${alias}...`}
            </span>
          </div>
        ) : (
          result && (
            <>
              {renderOutputLines(result.rawOutput, result.summary, Boolean(result.verbose))}
              <div className="pt-0.5 text-[10.5px] text-terminal-muted">
                [SSHift] {zh ? "密钥: " : "Key: "}
                {keyPath || (zh ? "系统默认" : "System default")}
                {keyAlgorithm ? ` (${keyAlgorithm})` : ""}
                {" · "}
                {zh ? `延迟 ${result.latencyMs}ms` : `${result.latencyMs}ms`}
              </div>
            </>
          )
        )}
      </div>
    </div>
  );
}
