import { useMemo } from "react";
import {
  ArrowLeftRight,
  Compass,
  Download,
  FileDiff as FileDiffIcon,
  FolderGit2,
  KeyRound,
  LayoutDashboard,
  Lock,
  RefreshCw,
  Search,
  Server,
  Settings,
  Terminal,
  Users,
} from "lucide-react";
import { SshiftLogo } from "@/components/PlatformIcon";
import { SshTestTerminal } from "@/components/SshTestTerminal";
import { Badge, Button, StatusDot } from "@/components/ui";
import { countDraftChanges, useAppStore, useI18n } from "@/stores/appStore";
import { useUpdaterStore } from "@/stores/updaterStore";
import { cn, hasRepoIssue, isTauriRuntime } from "@/lib/utils";
import type { NavPage } from "@/types/models";

export function AppShell({
  children,
  onOpenCommandPalette,
  onRequestRefresh,
}: {
  children: React.ReactNode;
  onOpenCommandPalette?: () => void;
  onRequestRefresh?: () => void;
}) {
  const { zh, t } = useI18n();
  const page = useAppStore((s) => s.page);
  const setPage = useAppStore((s) => s.setPage);
  const health = useAppStore((s) => s.health);
  const committed = useAppStore((s) => s.committedConfig);
  const draft = useAppStore((s) => s.draftConfig);
  const keys = useAppStore((s) => s.keys);
  const compiledRules = useAppStore((s) => s.compiledRules);
  const loading = useAppStore((s) => s.loading);
  const loadBootstrap = useAppStore((s) => s.loadBootstrap);
  const openDiffPreview = useAppStore((s) => s.openDiffPreview);
  const setShowWizard = useAppStore((s) => s.setShowWizard);
  const setShowCloneModal = useAppStore((s) => s.setShowCloneModal);
  const showSshHostsDrawer = useAppStore((s) => s.showSshHostsDrawer);
  const openSshHostsDrawer = useAppStore((s) => s.openSshHostsDrawer);
  const testLogs = useAppStore((s) => s.testLogs);
  const terminalOpen = useAppStore((s) => s.terminalOpen);
  const reopenTestTerminal = useAppStore((s) => s.reopenTestTerminal);
  const sshHostsCount = (draft.sshHosts ?? []).length;
  const scanResult = useAppStore((s) => s.scanResult);
  const updateStatus = useUpdaterStore((s) => s.status);
  const availableVersion = useUpdaterStore((s) => s.availableVersion);
  const hasUpdateBadge =
    Boolean(availableVersion) &&
    (updateStatus === "available" ||
      updateStatus === "downloading" ||
      updateStatus === "installing");

  const pendingCount = useMemo(
    () => countDraftChanges(committed, draft),
    [committed, draft],
  );
  const isMac = health?.os === "macos" || (!health && navigator.platform.includes("Mac"));
  const modKey = isMac ? "⌘" : "Ctrl+";
  const activeRulesCount = compiledRules.filter((r) => r.enabled).length;
  const badKeysCount = keys.filter((k) => k.hasPrivateKey && !k.permissionOk).length;
  const scannedReposCount = scanResult ? scanResult.repos.length : undefined;
  const anomalyReposCount = (scanResult?.repos ?? []).filter(hasRepoIssue).length;
  const isReadOnly = committed.protectionMode === "read_only";
  const hasHiddenTerminalLogs = !terminalOpen && testLogs.length > 0;

  const primaryNav: Array<{
    id: NavPage;
    label: string;
    icon: React.ComponentType<{ className?: string }>;
    count?: number;
    warn?: boolean;
  }> = [
    { id: "dashboard", label: t.nav.dashboard, icon: LayoutDashboard },
    {
      id: "profiles",
      label: t.nav.profiles,
      icon: Users,
      count: draft.profiles.length,
    },
    {
      id: "keys",
      label: t.nav.keys,
      icon: KeyRound,
      count: keys.length,
      warn: badKeysCount > 0,
    },
    {
      id: "rules",
      label: t.nav.rules,
      icon: ArrowLeftRight,
      count: activeRulesCount,
    },
    {
      id: "repos",
      label: t.nav.repos,
      icon: FolderGit2,
      count: scannedReposCount,
      warn: anomalyReposCount > 0,
    },
  ];

  const guardTone =
    draft.protectionMode === "strict"
      ? "success"
      : draft.protectionMode === "default_fallback"
        ? "warning"
        : "neutral";

  const guardLabel =
    draft.protectionMode === "strict"
      ? t.protection.strictShort
      : draft.protectionMode === "default_fallback"
        ? t.protection.fallbackShort
        : t.protection.readOnlyShort;

  return (
    <div className="flex h-screen w-screen overflow-hidden bg-background text-foreground">
      {/* macOS / OrbStack inspired sidebar rail */}
      <aside className="no-select flex w-[216px] shrink-0 flex-col border-r border-border bg-sidebar">
        {/* Traffic-light safe drag header (seamless, no harsh cross-line) */}
        <div
          data-tauri-drag-region
          className={cn(
            "drag-region flex h-[48px] items-center gap-2 px-3.5",
            isMac && isTauriRuntime() && "pl-[78px]",
          )}
        >
          <SshiftLogo size={20} />
          <span className="text-[13.5px] font-semibold tracking-[-0.02em] text-foreground">
            {t.appName}
          </span>
        </div>

        {/* Navigation links */}
        <nav className="flex-1 overflow-y-auto px-2.5 pt-1 pb-3 space-y-4">
          <div className="space-y-[2px]">
            {primaryNav.map((item) => {
              const Icon = item.icon;
              const active = page === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setPage(item.id)}
                  className={cn(
                    "group flex w-full items-center justify-between rounded-[7px] px-2.5 py-[6.5px] text-[12.5px] transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                    active
                      ? "bg-black/[0.068] font-medium text-foreground dark:bg-white/[0.095]"
                      : "font-normal text-foreground/72 hover:bg-black/[0.038] hover:text-foreground dark:text-foreground/68 dark:hover:bg-white/[0.05]",
                  )}
                >
                  <span className="flex items-center gap-2.5 min-w-0">
                    <Icon
                      className={cn(
                        "h-[15px] w-[15px] shrink-0 transition-opacity",
                        active ? "opacity-95 text-foreground" : "opacity-55 group-hover:opacity-85",
                      )}
                    />
                    <span className="truncate">{item.label}</span>
                  </span>
                  {item.count !== undefined && (
                    <span
                      className={cn(
                        "ml-1.5 font-mono text-[10.5px] tabular-nums",
                        item.warn
                          ? "rounded-full bg-amber-500/15 px-1.5 py-[1px] font-semibold text-amber-700 dark:text-amber-300"
                          : active
                            ? "text-foreground/70"
                            : "text-muted-foreground/75",
                      )}
                    >
                      {item.count}
                    </span>
                  )}
                </button>
              );
            })}

            {/* First-class SSH Hosts sidebar entry */}
            <button
              type="button"
              onClick={() => openSshHostsDrawer()}
              title={zh ? "管理 VPS / Linux 服务器 SSH 连接" : "Manage VPS / Linux server SSH connections"}
              className={cn(
                "group flex w-full items-center justify-between rounded-[7px] px-2.5 py-[6.5px] text-[12.5px] transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                showSshHostsDrawer
                  ? "bg-black/[0.068] font-medium text-foreground dark:bg-white/[0.095]"
                  : "font-normal text-foreground/72 hover:bg-black/[0.038] hover:text-foreground dark:text-foreground/68 dark:hover:bg-white/[0.05]",
              )}
            >
              <span className="flex items-center gap-2.5 min-w-0">
                <Server
                  className={cn(
                    "h-[15px] w-[15px] shrink-0 transition-opacity",
                    showSshHostsDrawer ? "opacity-95 text-foreground" : "opacity-55 group-hover:opacity-85",
                  )}
                />
                <span className="truncate">{zh ? "SSH 主机" : "SSH Hosts"}</span>
              </span>
              <span
                className={cn(
                  "ml-1.5 font-mono text-[10.5px] tabular-nums",
                  showSshHostsDrawer ? "text-foreground/70" : "text-muted-foreground/75",
                )}
              >
                {sshHostsCount}
              </span>
            </button>
          </div>

          <div className="space-y-[2px]">
            <div className="px-2.5 pb-1 text-[10px] font-semibold uppercase tracking-[0.06em] text-muted-foreground/70">
              {zh ? "系统" : "System"}
            </div>
            <button
              type="button"
              onClick={() => setPage("config")}
              className={cn(
                "group flex w-full items-center justify-between rounded-[7px] px-2.5 py-[6.5px] text-[12.5px] transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                page === "config"
                  ? "bg-black/[0.068] font-medium text-foreground dark:bg-white/[0.095]"
                  : "font-normal text-foreground/72 hover:bg-black/[0.038] hover:text-foreground dark:text-foreground/68 dark:hover:bg-white/[0.05]",
              )}
            >
              <span className="flex items-center gap-2.5 min-w-0">
                <FileDiffIcon
                  className={cn(
                    "h-[15px] w-[15px] shrink-0",
                    page === "config" ? "opacity-95" : "opacity-55 group-hover:opacity-85",
                  )}
                />
                <span className="truncate">{t.nav.config}</span>
              </span>
              {pendingCount > 0 && (
                <span className="rounded-full bg-amber-500/18 px-1.5 py-[1px] font-mono text-[10.5px] font-semibold tabular-nums text-amber-800 dark:text-amber-300">
                  {pendingCount}
                </span>
              )}
            </button>
            <button
              type="button"
              onClick={() => setPage("settings")}
              className={cn(
                "group flex w-full items-center justify-between rounded-[7px] px-2.5 py-[6.5px] text-[12.5px] transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                page === "settings"
                  ? "bg-black/[0.068] font-medium text-foreground dark:bg-white/[0.095]"
                  : "font-normal text-foreground/72 hover:bg-black/[0.038] hover:text-foreground dark:text-foreground/68 dark:hover:bg-white/[0.05]",
              )}
            >
              <span className="flex items-center gap-2.5 min-w-0">
                <Settings
                  className={cn(
                    "h-[15px] w-[15px] shrink-0",
                    page === "settings" ? "opacity-95" : "opacity-55 group-hover:opacity-85",
                  )}
                />
                <span className="truncate">{t.nav.settings}</span>
              </span>
              {hasUpdateBadge && (
                <span className="ml-1.5 rounded-full bg-emerald-500/18 px-1.5 py-[1px] font-mono text-[10px] font-semibold tabular-nums text-emerald-700 dark:text-emerald-300">
                  v{availableVersion}
                </span>
              )}
            </button>
          </div>
        </nav>

        {/* Bottom Guard Status Pill */}
        <div className="p-2.5 pt-1">
          <button
            type="button"
            onClick={() => setPage("settings")}
            className="flex w-full items-center justify-between gap-2 rounded-[8px] border border-border bg-card/75 px-3 py-2 text-[11.5px] transition-colors hover:bg-card cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          >
            <span className="flex items-center gap-2 min-w-0">
              <StatusDot tone={guardTone} />
              <span className="truncate font-medium text-foreground/90">
                {guardLabel}
              </span>
            </span>
            <span className="text-[10px] text-muted-foreground shrink-0">
              {t.protection.label}
            </span>
          </button>
        </div>
      </aside>

      {/* Main Content Canvas */}
      <div className="flex flex-1 flex-col min-w-0 overflow-hidden bg-background">
        {/* Seamless translucent titlebar */}
        <header
          data-tauri-drag-region
          className="drag-region no-select flex h-[48px] shrink-0 items-center justify-between gap-3 px-6 bg-background/80 backdrop-blur-md"
        >
          <div className="flex items-center gap-2.5 min-w-0">
            <span className="text-[12.5px] font-medium text-muted-foreground truncate">
              {t.nav[page]}
            </span>
            {!isTauriRuntime() && (
              <Badge variant="outline" className="no-drag text-[10px]">
                {t.browserPreview}
              </Badge>
            )}
          </div>

          <div className="no-drag flex items-center gap-1.5 shrink-0">
            {onOpenCommandPalette && (
              <button
                type="button"
                onClick={onOpenCommandPalette}
                title={zh ? `快速命令面板 (${modKey}K)` : `Command Palette (${modKey}K)`}
                aria-label={zh ? "快速命令面板" : "Command Palette"}
                className="inline-flex h-[24px] items-center gap-1.5 rounded-[6px] border border-border bg-card/75 px-2 text-[11px] text-muted-foreground transition-colors hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring cursor-pointer"
              >
                <Search className="h-3 w-3 shrink-0" />
                <kbd className="font-mono text-[10px] text-muted-foreground/85">{modKey}K</kbd>
              </button>
            )}

            {hasHiddenTerminalLogs && (
              <Button
                variant="outline"
                size="xs"
                onClick={reopenTestTerminal}
                title={zh ? "重新展开上次 SSH 测试终端" : "Reopen last SSH test terminal"}
                aria-label={zh ? "重新展开测试终端" : "Reopen test terminal"}
              >
                <Terminal className="h-3.5 w-3.5" />
                <span>{zh ? "测试日志" : "Logs"}</span>
                <span className="rounded-full bg-muted px-1.5 py-0 font-mono text-[10px] tabular-nums">
                  {testLogs.length}
                </span>
              </Button>
            )}

            <Button
              variant="ghost"
              size="xs"
              onClick={() => openSshHostsDrawer()}
              title={zh ? "SSH 主机（VPS / Linux 服务器）" : "SSH Hosts (VPS / Servers)"}
              aria-label={zh ? "SSH 主机" : "SSH Hosts"}
            >
              <Server className="h-3.5 w-3.5" />
              <span className="hidden md:inline">{zh ? "SSH 主机" : "SSH Hosts"}</span>
              {sshHostsCount > 0 && (
                <span className="rounded-full bg-black/[0.07] dark:bg-white/[0.11] px-1.5 py-[0.5px] font-mono text-[10px] tabular-nums text-foreground/80">
                  {sshHostsCount}
                </span>
              )}
            </Button>

            <Button
              variant="ghost"
              size="xs"
              onClick={() => setShowCloneModal(true)}
              title={t.repos.smartClone}
              aria-label={t.repos.smartClone}
            >
              <Download className="h-3.5 w-3.5" />
              <span className="hidden md:inline">{t.repos.smartClone}</span>
            </Button>

            <Button
              variant="ghost"
              size="xs"
              onClick={() => {
                setShowWizard(true);
                void loadBootstrap({ preserveDraft: true });
              }}
              title={t.topbar.wizard}
              aria-label={t.topbar.wizard}
            >
              <Compass className="h-3.5 w-3.5" />
              <span className="hidden md:inline">{t.topbar.wizard}</span>
            </Button>

            <Button
              variant="ghost"
              size="icon-sm"
              onClick={() => {
                if (onRequestRefresh) onRequestRefresh();
                else void loadBootstrap();
              }}
              disabled={loading}
              title={`${t.topbar.refresh} (${modKey}R)`}
              aria-label={t.topbar.refresh}
            >
              <RefreshCw className={cn("h-3.5 w-3.5", loading && "animate-spin")} />
            </Button>

            <span className="mx-0.5 h-3.5 w-px bg-border" />

            {pendingCount > 0 ? (
              <button
                type="button"
                onClick={() =>
                  void openDiffPreview({
                    reason: zh ? "应用暂存的草稿变更" : "Apply staged draft changes",
                  })
                }
                className="inline-flex h-[26px] shrink-0 whitespace-nowrap items-center gap-1.5 rounded-full border border-amber-500/35 bg-amber-500/[0.12] px-2.5 text-[11px] font-medium tabular-nums text-amber-800 hover:bg-amber-500/[0.18] dark:text-amber-300 transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
              >
                <StatusDot tone="warning" pulse />
                {t.topbar.pendingChanges} {pendingCount}
              </button>
            ) : (
              <span
                title={t.topbar.syncedTip}
                className="inline-flex h-[26px] shrink-0 whitespace-nowrap items-center gap-1.5 rounded-full border border-border bg-card/70 px-2.5 text-[11px] text-muted-foreground cursor-default"
              >
                <StatusDot tone="success" />
                {t.topbar.synced}
              </span>
            )}
          </div>
        </header>

        {/* Scrollable page body */}
        <main
          className={cn(
            "flex-1 overflow-y-auto px-7 xl:px-10 pt-2",
            page === "config" ? "pb-6" : "pb-12",
          )}
        >
          <div className="space-y-4 w-full">
            {/* Discreet inset read-only pill bar instead of heavy full-bleed yellow strip */}
            {isReadOnly && (
              <div className="flex items-center justify-between gap-2 rounded-[9px] border border-border bg-card/80 px-3.5 py-2 text-[11.5px] text-muted-foreground">
                <span className="flex items-center gap-2 min-w-0 flex-1">
                  <Lock className="h-3.5 w-3.5 shrink-0 text-amber-600 dark:text-amber-400" />
                  <span className="truncate">{t.protection.readOnlyBanner}</span>
                </span>
                {page !== "settings" && (
                  <button
                    type="button"
                    onClick={() => setPage("settings")}
                    className="shrink-0 rounded-[5px] border border-border bg-background px-2 py-0.5 text-[11px] font-medium text-foreground hover:bg-accent cursor-pointer transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                  >
                    {t.protection.switchNow}
                  </button>
                )}
              </div>
            )}
            {children}
          </div>
        </main>
        <SshTestTerminal />
      </div>
    </div>
  );
}
