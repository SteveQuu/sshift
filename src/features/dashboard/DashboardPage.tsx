import { useEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  AlertCircle,
  AlertTriangle,
  ArrowRight,
  ArrowUpRight,
  Check,
  CheckCircle2,
  ChevronRight,
  Compass,
  Copy,
  Info,
  KeyRound,
  Lock,
  Plus,
  Users,
} from "lucide-react";
import { AliasChipList } from "@/components/OverflowList";
import { PlatformIcon, SshiftLogo } from "@/components/PlatformIcon";
import { Badge, Button, Card, StatusDot } from "@/components/ui";
import { api } from "@/lib/ipc";
import {
  cn,
  copyToClipboard,
  formatRelativeTime,
  hasRepoIssue,
  isEndpointSynced,
  matchSshKeyMeta,
  parseBackendError,
} from "@/lib/utils";
import { useAppStore, useI18n } from "@/stores/appStore";
import type { Profile, ValidationIssue } from "@/types/models";

function shortenSshVersion(raw: string | null | undefined): string {
  if (!raw) return "—";
  const first = raw.split(",")[0]?.trim() || raw.trim();
  return first.replace(/^OpenSSH_/, "OpenSSH ");
}

function shortenPath(raw: string): string {
  const parts = raw.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] || raw;
}

interface AttentionItem {
  id: string;
  severity: "error" | "warning" | "info";
  message: string;
  actionLabel?: string;
  disabled?: boolean;
  disabledTip?: string;
  onClick?: () => void;
}

export function DashboardPage({
  onQuickNewProfile,
  onEditProfile,
}: {
  onQuickNewProfile: () => void;
  onEditProfile: (profile: Profile) => void;
}) {
  const { zh, t } = useI18n();
  const health = useAppStore((s) => s.health);
  const discovery = useAppStore((s) => s.discovery);
  const committed = useAppStore((s) => s.committedConfig);
  const draft = useAppStore((s) => s.draftConfig);
  const keys = useAppStore((s) => s.keys);
  const compiledRules = useAppStore((s) => s.compiledRules);
  const issues = useAppStore((s) => s.issues);
  const lastTests = useAppStore((s) => s.lastTests);
  const testingAll = useAppStore((s) => s.testingAll);
  const testingEndpoints = useAppStore((s) => s.testingEndpoints);
  const scanResult = useAppStore((s) => s.scanResult);
  const setPage = useAppStore((s) => s.setPage);
  const navigateToConfigTab = useAppStore((s) => s.navigateToConfigTab);
  const openSshHostsDrawer = useAppStore((s) => s.openSshHostsDrawer);
  const navigateToRepos = useAppStore((s) => s.navigateToRepos);
  const navigateToKey = useAppStore((s) => s.navigateToKey);
  const refreshKeys = useAppStore((s) => s.refreshKeys);
  const setShowWizard = useAppStore((s) => s.setShowWizard);
  const testAllEndpoints = useAppStore((s) => s.testAllEndpoints);
  const testEndpoint = useAppStore((s) => s.testEndpoint);
  const inspectEndpointTest = useAppStore((s) => s.inspectEndpointTest);
  const loadBootstrap = useAppStore((s) => s.loadBootstrap);
  const addToast = useAppStore((s) => s.addToast);

  const [copiedPubRow, setCopiedPubRow] = useState<string | null>(null);
  const copyPubTimerRef = useRef<number | null>(null);
  const [showAllAttention, setShowAllAttention] = useState(false);

  useEffect(() => {
    return () => {
      if (copyPubTimerRef.current !== null) {
        window.clearTimeout(copyPubTimerRef.current);
      }
    };
  }, []);

  const isReadOnly = committed.protectionMode === "read_only";
  const readOnlyTip = zh
    ? "当前处于只读模式，请先前往设置切换防串号模式"
    : "Read-only mode active; switch guard mode in Settings";
  const uncommittedTestTip = zh
    ? "该连接存在未生效的草稿变更，请先应用后再测试"
    : "Apply pending draft changes before testing this endpoint";

  const enabledProfiles = draft.profiles.filter((p) => p.enabled);
  const hasEnabledCommitted = committed.profiles.some((p) => p.enabled);
  const unsafeKeys = keys.filter((k) => k.hasPrivateKey && !k.permissionOk).length;
  const activeRules = compiledRules.filter((r) => r.enabled).length;
  const scannedRepos = scanResult?.repos ?? [];
  const hasRealScan =
    scanResult !== null &&
    (scanResult.scannedRoots.length > 0 || scannedRepos.length > 0);
  const repoIssueCount = useMemo(
    () => scannedRepos.filter(hasRepoIssue).length,
    [scannedRepos],
  );

  const guardLabel =
    committed.protectionMode === "strict"
      ? t.protection.strict
      : committed.protectionMode === "default_fallback"
        ? t.protection.fallback
        : t.protection.readOnly;

  const guardTone =
    committed.protectionMode === "strict"
      ? "success"
      : committed.protectionMode === "default_fallback"
        ? "warning"
        : "neutral";

  const sshPermMode = health?.sshDirPermissionMode || "—";

  const fixSshDir = async () => {
    try {
      await api.fixKeyPermissions("__ssh_dir__");
      await loadBootstrap({ preserveDraft: true });
      addToast(
        "success",
        zh ? "已修复 ~/.ssh 目录权限（0700）" : "Fixed ~/.ssh permissions (0700)",
      );
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    }
  };

  const resolveIssueAction = (
    issue: ValidationIssue,
  ): { onClick: () => void; label: string; disabled?: boolean; disabledTip?: string } | null => {
    if (issue.code === "KEY_PERMISSION_UNSAFE") {
      return { onClick: () => setPage("keys"), label: zh ? "去修复" : "Fix in Keys" };
    }
    if (issue.code === "RULE_OVERLAP") {
      return { onClick: () => setPage("rules"), label: zh ? "查看规则" : "View Rules" };
    }
    if (issue.code === "GIT_VERSION_TOO_OLD") {
      return { onClick: () => setPage("settings"), label: zh ? "检查设置" : "Settings" };
    }
    if (issue.code === "STRICT_NO_PROFILES") {
      return { onClick: () => setPage("profiles"), label: zh ? "前往配置" : "Profiles" };
    }
    if (issue.profileId) {
      const target = draft.profiles.find((p) => p.id === issue.profileId);
      if (target) {
        return {
          onClick: () => onEditProfile(target),
          label: zh ? "编辑账号" : "Edit",
          disabled: isReadOnly,
          disabledTip: readOnlyTip,
        };
      }
      return { onClick: () => setPage("profiles"), label: zh ? "前往账号" : "Profiles" };
    }
    if (
      issue.endpointId &&
      (draft.sshHosts ?? []).some((h) => h.id === issue.endpointId)
    ) {
      const targetHostId = issue.endpointId;
      return {
        onClick: () => openSshHostsDrawer({ focusHostId: targetHostId }),
        label: zh ? "查看主机" : "View Host",
      };
    }
    if (issue.code === "HOST_CONFLICT_EXTERNAL") {
      return {
        onClick: () => navigateToConfigTab("viewer"),
        label: zh ? "查看配置" : "View Config",
      };
    }
    return null;
  };

  // Unified exception-only attention queue (empty whenever everything is healthy)
  const attentionItems: AttentionItem[] = [];

  if (health && !health.gitAvailable) {
    attentionItems.push({
      id: "missing-git",
      severity: "error",
      message: zh
        ? "未检测到 Git，请先安装或在设置中指定可执行路径"
        : "Git not found — install Git or configure its path in Settings",
      actionLabel: zh ? "前往设置" : "Settings",
      onClick: () => setPage("settings"),
    });
  }
  if (health && !health.sshAvailable) {
    attentionItems.push({
      id: "missing-ssh",
      severity: "error",
      message: zh
        ? "未检测到 OpenSSH 客户端，请在设置中指定可执行路径"
        : "OpenSSH client not found — configure its path in Settings",
      actionLabel: zh ? "前往设置" : "Settings",
      onClick: () => setPage("settings"),
    });
  }
  if (health && !health.sshDirPermissionOk) {
    attentionItems.push({
      id: "ssh-dir-perm",
      severity: "warning",
      message: zh
        ? `~/.ssh 目录权限过宽（当前 ${sshPermMode}，建议仅当前用户可访问）`
        : `~/.ssh directory permissions are too open (${sshPermMode})`,
      actionLabel: t.dashboard.fixNow,
      disabled: isReadOnly,
      disabledTip: readOnlyTip,
      onClick: () => void fixSshDir(),
    });
  }
  if (unsafeKeys > 0 && !issues.some((i) => i.code === "KEY_PERMISSION_UNSAFE")) {
    attentionItems.push({
      id: "unsafe-keys",
      severity: "warning",
      message: zh
        ? `${unsafeKeys} 个 SSH 私钥权限过宽，OpenSSH 可能会拒绝使用`
        : `${unsafeKeys} SSH private key(s) have overly permissive permissions`,
      actionLabel: zh ? "前往修复" : "Open Keys",
      onClick: () => setPage("keys"),
    });
  }
  if (
    health?.gitAvailable &&
    !health.gitVersionSupported &&
    !issues.some((i) => i.code === "GIT_VERSION_TOO_OLD")
  ) {
    attentionItems.push({
      id: "git-version-old",
      severity: "warning",
      message: zh
        ? `当前 Git 版本为 ${health.gitVersion}，低于 2.36 将不支持按远程仓库地址自动匹配`
        : `Git ${health.gitVersion} is below 2.36; remote URL matching requires an upgrade`,
      actionLabel: zh ? "查看设置" : "Settings",
      onClick: () => setPage("settings"),
    });
  }
  issues.forEach((issue, idx) => {
    const act = resolveIssueAction(issue);
    attentionItems.push({
      id: `issue-${issue.code}-${idx}`,
      severity: issue.severity,
      message: zh ? issue.messageZh : issue.messageEn,
      actionLabel: act?.label,
      disabled: act?.disabled,
      disabledTip: act?.disabledTip,
      onClick: act?.onClick,
    });
  });
  if (hasRealScan && repoIssueCount > 0) {
    attentionItems.push({
      id: "repo-issues",
      severity: "warning",
      message: zh
        ? `${repoIssueCount} 个本地仓库存在身份缺失、覆盖或串号风险`
        : `${repoIssueCount} local repository(s) need identity attention`,
      actionLabel: zh ? "查看仓库" : "Inspect",
      onClick: () => navigateToRepos({ mode: "issues" }),
    });
  }
  for (const p of draft.profiles) {
    if (!p.enabled) continue;
    for (const ep of p.endpoints) {
      const res = lastTests[ep.id];
      if (res && !res.success) {
        attentionItems.push({
          id: `ssh-fail-${ep.id}`,
          severity: "warning",
          message: zh
            ? `账号「${p.name}」（${res.targetHost}）连接测试失败：${res.summary}`
            : `SSH check failed for "${p.name}" (${res.targetHost}): ${res.summary}`,
          actionLabel: zh ? "检查账号" : "Edit",
          disabled: isReadOnly,
          disabledTip: readOnlyTip,
          onClick: () => onEditProfile(p),
        });
      }
    }
  }

  const errorItemsCount = attentionItems.filter((i) => i.severity === "error").length;
  const warnItemsCount = attentionItems.filter((i) => i.severity === "warning").length;

  const statusTone: "danger" | "warning" | "readonly" | "success" =
    errorItemsCount > 0
      ? "danger"
      : warnItemsCount > 0
        ? "warning"
        : isReadOnly
          ? "readonly"
          : "success";

  const statusTitle =
    statusTone === "danger"
      ? zh
        ? `检测到 ${errorItemsCount} 项错误，需要处理`
        : `${errorItemsCount} error(s) require attention`
      : statusTone === "warning"
        ? zh
          ? `有 ${warnItemsCount} 项待处理提醒`
          : `${warnItemsCount} item(s) need attention`
        : statusTone === "readonly"
          ? zh
            ? "当前处于只读观察模式"
            : "Read-Only Observe Mode"
          : draft.profiles.length === 0
            ? zh
              ? "环境就绪，尚未添加账号"
              : "Environment ready — no profiles yet"
            : zh
              ? "一切运行正常"
              : "All systems normal";

  const statusSubtitle =
    statusTone === "danger" || statusTone === "warning"
      ? zh
        ? "点击下方条目可直接修复或定位到对应配置。"
        : "Select an item below to fix or jump directly to the relevant setting."
      : statusTone === "readonly"
        ? zh
          ? "已锁定所有本机配置写入，仅展示当前状态；未发现其他异常。"
          : "Local config writes are locked; no other issues detected."
        : draft.profiles.length === 0
          ? zh
            ? "本机 Git 与 SSH 环境正常，新建账号或导入现有配置即可启用自动路由。"
            : "Git and SSH are ready. Create a profile or run the Import Wizard to get started."
          : zh
            ? `已启用 ${enabledProfiles.length} 个托管账号，未发现配置冲突、权限异常${hasRealScan ? "或仓库串号风险" : ""}。`
            : `${enabledProfiles.length} managed profile(s) active with no conflicts or permission issues.`;

  const endpointRows = draft.profiles.flatMap((p) =>
    (p.endpoints.length > 0 ? p.endpoints : [null]).map((ep, idx) => ({
      profile: p,
      endpoint: ep,
      rowKey: `${p.id}-${ep?.id ?? idx}`,
    })),
  );

  return (
    <div className="space-y-6">
      {/* Header */}
      <div className="flex flex-wrap items-end justify-between gap-3">
        <div>
          <h1 className="text-[21px] font-semibold tracking-[-0.025em]">
            {t.dashboard.title}
          </h1>
          <p className="mt-0.5 text-[12.5px] text-muted-foreground">
            {t.dashboard.subtitle}
          </p>
        </div>
        <div className="flex items-center gap-2">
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
            {testingAll ? t.dashboard.testingAll : t.dashboard.testAll}
          </Button>
          <Button
            disabled={isReadOnly}
            title={isReadOnly ? readOnlyTip : undefined}
            onClick={onQuickNewProfile}
          >
            <Plus className="h-3.5 w-3.5" />
            {t.dashboard.newProfile}
          </Button>
        </div>
      </div>

      {/* 1. Unified Global Status & 4-Column KPI Card */}
      <Card className="overflow-hidden">
        <div className="flex flex-wrap items-center justify-between gap-4 px-5 py-4">
          <div className="flex items-center gap-3.5 min-w-0 flex-1">
            <div
              className={cn(
                "flex h-10 w-10 shrink-0 items-center justify-center rounded-full border",
                statusTone === "success" &&
                  "border-emerald-500/25 bg-emerald-500/10 text-emerald-600 dark:text-emerald-400",
                statusTone === "warning" &&
                  "border-amber-500/30 bg-amber-500/10 text-amber-600 dark:text-amber-400",
                statusTone === "danger" &&
                  "border-red-500/30 bg-red-500/10 text-red-600 dark:text-red-400",
                statusTone === "readonly" &&
                  "border-border bg-muted text-muted-foreground",
              )}
            >
              {statusTone === "success" ? (
                <CheckCircle2 className="h-5 w-5" />
              ) : statusTone === "warning" ? (
                <AlertTriangle className="h-5 w-5" />
              ) : statusTone === "danger" ? (
                <AlertCircle className="h-5 w-5" />
              ) : (
                <Lock className="h-4.5 w-4.5" />
              )}
            </div>
            <div className="min-w-0">
              <div className="text-[15px] font-semibold tracking-[-0.015em] text-foreground">
                {statusTitle}
              </div>
              <p className="mt-0.5 text-[12px] text-muted-foreground">
                {statusSubtitle}
              </p>
            </div>
          </div>

          <button
            type="button"
            onClick={() => setPage("settings")}
            title={zh ? "前往设置调整防串号保护模式" : "Change guard mode in Settings"}
            className="group inline-flex shrink-0 items-center gap-1.5 rounded-full border border-border bg-muted/40 px-3 py-1 text-[11.5px] text-muted-foreground transition-colors hover:border-foreground/25 hover:text-foreground cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          >
            <StatusDot tone={guardTone} />
            <span>{guardLabel}</span>
            <ChevronRight className="h-3.5 w-3.5 opacity-55 transition-transform group-hover:translate-x-0.5" />
          </button>
        </div>

        {/* Integrated 4-Column Connected KPI Strip */}
        <div className="grid grid-cols-2 border-t border-border bg-muted/[0.16] lg:grid-cols-4">
          <button
            type="button"
            onClick={() => setPage("profiles")}
            className="group flex flex-col justify-between border-r border-b border-border lg:border-b-0 px-5 py-3.5 text-left transition-colors hover:bg-accent/55 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
          >
            <div className="flex items-center justify-between text-[11.5px] font-medium text-muted-foreground">
              <span>{t.dashboard.metricProfiles}</span>
              <ArrowUpRight className="h-3.5 w-3.5 opacity-0 -translate-y-0.5 transition-all group-hover:opacity-60 group-hover:translate-y-0" />
            </div>
            <div className="mt-2 flex items-baseline gap-2">
              <span className="font-mono text-[24px] font-semibold leading-none tracking-[-0.035em] tabular-nums text-foreground">
                {draft.profiles.length}
              </span>
              <span className="text-[11px] text-muted-foreground tabular-nums">
                {enabledProfiles.length} {t.dashboard.metricProfilesSub}
              </span>
            </div>
          </button>

          <button
            type="button"
            onClick={() => setPage("keys")}
            className="group flex flex-col justify-between border-b border-border lg:border-b-0 lg:border-r px-5 py-3.5 text-left transition-colors hover:bg-accent/55 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
          >
            <div className="flex items-center justify-between text-[11.5px] font-medium text-muted-foreground">
              <span className="flex items-center gap-1.5">
                {t.dashboard.metricKeys}
                {unsafeKeys > 0 && <StatusDot tone="warning" />}
              </span>
              <ArrowUpRight className="h-3.5 w-3.5 opacity-0 -translate-y-0.5 transition-all group-hover:opacity-60 group-hover:translate-y-0" />
            </div>
            <div className="mt-2 flex items-baseline gap-2">
              <span className="font-mono text-[24px] font-semibold leading-none tracking-[-0.035em] tabular-nums text-foreground">
                {keys.length}
              </span>
              <span
                className={cn(
                  "text-[11px] tabular-nums",
                  unsafeKeys > 0
                    ? "font-medium text-amber-600 dark:text-amber-400"
                    : "text-muted-foreground",
                )}
              >
                {unsafeKeys > 0
                  ? `${unsafeKeys} ${t.dashboard.metricKeysSub}`
                  : zh
                    ? "权限安全"
                    : "all secure"}
              </span>
            </div>
          </button>

          <button
            type="button"
            onClick={() => setPage("rules")}
            className="group flex flex-col justify-between border-r border-border px-5 py-3.5 text-left transition-colors hover:bg-accent/55 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
          >
            <div className="flex items-center justify-between text-[11.5px] font-medium text-muted-foreground">
              <span>{t.dashboard.metricRules}</span>
              <ArrowUpRight className="h-3.5 w-3.5 opacity-0 -translate-y-0.5 transition-all group-hover:opacity-60 group-hover:translate-y-0" />
            </div>
            <div className="mt-2 flex items-baseline gap-2">
              <span className="font-mono text-[24px] font-semibold leading-none tracking-[-0.035em] tabular-nums text-foreground">
                {activeRules}
              </span>
              <span className="text-[11px] text-muted-foreground tabular-nums">
                {activeRules > 0
                  ? zh
                    ? "自动路由生效中"
                    : "auto-routing active"
                  : zh
                    ? "暂未配置规则"
                    : "no active rules"}
              </span>
            </div>
          </button>

          <button
            type="button"
            onClick={() => navigateToRepos({ mode: "all" })}
            className="group flex flex-col justify-between px-5 py-3.5 text-left transition-colors hover:bg-accent/55 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
          >
            <div className="flex items-center justify-between text-[11.5px] font-medium text-muted-foreground">
              <span className="flex items-center gap-1.5">
                {t.nav.repos}
                {hasRealScan && repoIssueCount > 0 && <StatusDot tone="warning" />}
              </span>
              <ArrowUpRight className="h-3.5 w-3.5 opacity-0 -translate-y-0.5 transition-all group-hover:opacity-60 group-hover:translate-y-0" />
            </div>
            <div className="mt-2 flex items-baseline gap-2">
              <span
                className={cn(
                  "font-mono text-[24px] font-semibold leading-none tracking-[-0.035em] tabular-nums",
                  hasRealScan ? "text-foreground" : "text-muted-foreground/45",
                )}
              >
                {hasRealScan ? scannedRepos.length : "—"}
              </span>
              <span
                className={cn(
                  "text-[11px] tabular-nums",
                  repoIssueCount > 0
                    ? "font-medium text-amber-600 dark:text-amber-400"
                    : "text-muted-foreground",
                )}
              >
                {!hasRealScan
                  ? zh
                    ? "前往扫描"
                    : "scan folders"
                  : repoIssueCount > 0
                    ? zh
                      ? `${repoIssueCount} 项待处理`
                      : `${repoIssueCount} need attention`
                    : zh
                      ? "全部正常"
                      : "all matched"}
              </span>
            </div>
          </button>
        </div>

        {attentionItems.length > 0 && (
          <div className="divide-y divide-border/70 border-t border-border bg-muted/25">
            {(showAllAttention ? attentionItems : attentionItems.slice(0, 3)).map((item) => {
              const icon =
                item.severity === "error" ? (
                  <AlertCircle className="h-3.5 w-3.5 shrink-0 text-red-600 dark:text-red-400" />
                ) : item.severity === "warning" ? (
                  <AlertTriangle className="h-3.5 w-3.5 shrink-0 text-amber-600 dark:text-amber-400" />
                ) : (
                  <Info className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                );

              return item.onClick ? (
                <button
                  key={item.id}
                  type="button"
                  disabled={item.disabled}
                  title={item.disabled ? item.disabledTip : item.actionLabel}
                  onClick={item.onClick}
                  className="group flex w-full items-center justify-between gap-3 px-5 py-2.5 text-left text-[12px] transition-colors enabled:hover:bg-accent/45 disabled:opacity-60 disabled:cursor-not-allowed cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
                >
                  <span className="flex items-center gap-2.5 min-w-0 text-foreground/90">
                    {icon}
                    <span className="leading-snug">{item.message}</span>
                  </span>
                  {item.actionLabel && (
                    <span className="inline-flex shrink-0 items-center gap-0.5 text-[11.5px] font-medium text-muted-foreground group-enabled:group-hover:text-foreground">
                      {item.actionLabel}
                      <ChevronRight className="h-3.5 w-3.5 opacity-60 transition-transform group-enabled:group-hover:translate-x-0.5" />
                    </span>
                  )}
                </button>
              ) : (
                <div
                  key={item.id}
                  className="flex items-center gap-2.5 px-5 py-2.5 text-[12px] text-foreground/90"
                >
                  {icon}
                  <span className="leading-snug">{item.message}</span>
                </div>
              );
            })}
            {attentionItems.length > 3 && (
              <button
                type="button"
                onClick={() => setShowAllAttention((v) => !v)}
                className="flex w-full items-center justify-center px-5 py-2 text-[11.5px] font-medium text-muted-foreground hover:bg-accent/40 hover:text-foreground cursor-pointer transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
              >
                {showAllAttention
                  ? zh
                    ? "收起提醒"
                    : "Show fewer"
                  : zh
                    ? `展开其余 ${attentionItems.length - 3} 条提醒`
                    : `Show ${attentionItems.length - 3} more`}
              </button>
            )}
          </div>
        )}
      </Card>

      {/* 2. Account Connectivity List */}
      <section className="space-y-2">
        <div className="flex items-center justify-between px-1">
          <div className="flex items-center gap-2">
            <h2 className="text-[12.5px] font-semibold text-muted-foreground">
              {t.dashboard.accountsOverview}
            </h2>
            {draft.profiles.length > 0 && (
              <span className="rounded-full bg-muted px-1.5 py-[1px] font-mono text-[10px] tabular-nums text-muted-foreground">
                {enabledProfiles.length === draft.profiles.length
                  ? draft.profiles.length
                  : `${enabledProfiles.length}/${draft.profiles.length}`}
              </span>
            )}
          </div>
          <Button variant="ghost" size="xs" onClick={() => setPage("profiles")}>
            {zh ? "管理全部" : "Manage"}
            <ArrowRight className="h-3 w-3" />
          </Button>
        </div>

        <Card className="overflow-hidden">
          {endpointRows.length === 0 ? (
            <div className="empty-grid flex flex-col items-center justify-center px-6 py-16 text-center">
              <div className="mb-3.5 flex h-11 w-11 items-center justify-center rounded-[12px] border border-border bg-card surface-control">
                {keys.length > 0 ? (
                  <SshiftLogo size={24} />
                ) : (
                  <Users className="h-5 w-5 text-muted-foreground" />
                )}
              </div>
              <p className="text-[14px] font-semibold text-foreground">
                {t.dashboard.noProfilesYet}
              </p>
              <p className="mt-1 max-w-sm text-[12px] leading-relaxed text-muted-foreground">
                {t.dashboard.noProfilesDesc}
              </p>
              <div className="mt-5 flex flex-wrap justify-center gap-2">
                <Button
                  size="sm"
                  disabled={isReadOnly}
                  title={isReadOnly ? readOnlyTip : undefined}
                  onClick={onQuickNewProfile}
                >
                  <Plus className="h-3.5 w-3.5" />
                  {t.dashboard.newProfile}
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  onClick={() => {
                    setShowWizard(true);
                    void loadBootstrap({ preserveDraft: true });
                  }}
                >
                  <Compass className="h-3.5 w-3.5" />
                  {t.topbar.wizard}
                </Button>
              </div>
            </div>
          ) : (
            <div className="divide-y divide-border">
              {endpointRows.map(({ profile: p, endpoint: ep, rowKey }) => {
                const testRes = ep ? lastTests[ep.id] : undefined;
                const busy = testingAll || (ep ? Boolean(testingEndpoints[ep.id]) : false);
                const targetHost = ep
                  ? ep.isDefaultHost
                    ? ep.hostname
                    : ep.aliases[0] || ep.hostname
                  : "";
                const keyMeta = ep
                  ? matchSshKeyMeta(keys, ep.keyId, ep.keyPath, {
                      os: health?.os,
                      homeDir: health?.homeDir,
                    })
                  : undefined;
                const pubKeyText = keyMeta?.publicKeyText?.trim() || "";
                const epSynced = ep ? isEndpointSynced(committed.profiles, p, ep) : false;
                const isCopiedPub = copiedPubRow === rowKey;

                return (
                  <div
                    key={rowKey}
                    className={cn(
                      "flex items-start sm:items-center justify-between gap-4 px-5 py-3.5 transition-colors hover:bg-accent/35",
                      !p.enabled && "opacity-55",
                    )}
                  >
                    <div className="flex items-start sm:items-center gap-3 min-w-0 flex-1">
                      <span
                        className="mt-1.5 sm:mt-0 h-2.5 w-2.5 shrink-0 rounded-full ring-2 ring-background"
                        style={{
                          backgroundColor: p.color,
                          boxShadow: `0 0 0 3px ${p.color}22`,
                        }}
                      />
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5 min-w-0">
                          <button
                            type="button"
                            disabled={isReadOnly}
                            onClick={() => onEditProfile(p)}
                            title={isReadOnly ? readOnlyTip : zh ? "点击编辑账号档案" : "Click to edit profile"}
                            className="text-[13.5px] font-medium text-foreground truncate max-w-[240px] text-left enabled:hover:underline underline-offset-2 enabled:cursor-pointer disabled:cursor-default"
                          >
                            {p.name}
                          </button>
                          {!p.enabled && (
                            <Badge variant="outline" className="text-[10px] py-0">
                              {t.common.disabled}
                            </Badge>
                          )}
                          <span className="font-mono text-[11.5px] text-muted-foreground truncate max-w-[280px]">
                            {p.gitUserEmail}
                          </span>
                        </div>

                        {ep ? (
                          <div className="mt-1 flex flex-wrap items-center gap-x-2.5 gap-y-1 text-[11.5px] text-muted-foreground">
                            <span className="inline-flex items-center gap-1 font-mono text-foreground/80">
                              <PlatformIcon
                                platform={ep.platform}
                                className="h-3 w-3 opacity-75 shrink-0"
                              />
                              {ep.hostname}
                              {ep.port !== 22 ? `:${ep.port}` : ""}
                            </span>
                            {ep.isDefaultHost && (
                              <span className="rounded-[4px] bg-muted/80 px-1.5 py-[0.5px] text-[10px] text-muted-foreground">
                                {t.profiles.defaultHostBadge}
                              </span>
                            )}
                            <AliasChipList
                              aliases={ep.aliases}
                              excludeHost={ep.hostname}
                              maxVisible={2}
                              mode="popover"
                            />
                            {(ep.keyId || ep.keyPath) &&
                              (keyMeta ? (
                                <button
                                  type="button"
                                  onClick={() => navigateToKey(keyMeta.id)}
                                  title={`${ep.keyPath || ep.keyId} · ${zh ? "点击前往 SSH 密钥页查看" : "View in SSH Keys"}`}
                                  className="inline-flex items-center gap-1 font-mono text-[10.5px] text-muted-foreground/85 max-w-[240px] hover:text-foreground hover:underline underline-offset-2 cursor-pointer transition-colors"
                                >
                                  <KeyRound className="h-2.5 w-2.5 opacity-65 shrink-0" />
                                  <span className="truncate">
                                    {ep.keyId || shortenPath(ep.keyPath)}
                                  </span>
                                  {keyMeta.hasPrivateKey && !keyMeta.permissionOk && (
                                    <StatusDot
                                      tone="warning"
                                      className="ml-0.5 h-1.5 w-1.5 shrink-0"
                                    />
                                  )}
                                </button>
                              ) : (
                                <span
                                  title={ep.keyPath || ep.keyId}
                                  className="inline-flex items-center gap-1 font-mono text-[10.5px] text-muted-foreground/85 max-w-[240px]"
                                >
                                  <KeyRound className="h-2.5 w-2.5 opacity-65 shrink-0" />
                                  <span className="truncate">
                                    {ep.keyId || shortenPath(ep.keyPath)}
                                  </span>
                                </span>
                              ))}
                          </div>
                        ) : (
                          <p className="mt-1 text-[11px] text-muted-foreground/75">
                            {zh ? "暂未配置 SSH 连接" : "No SSH endpoint configured"}
                          </p>
                        )}
                      </div>
                    </div>

                    <div className="flex items-center gap-2 shrink-0 pt-0.5 sm:pt-0">
                      <div className="mr-1.5 text-right">
                        {testRes && ep ? (
                          <button
                            type="button"
                            onClick={() => inspectEndpointTest(p.id, ep.id, targetHost)}
                            title={`${testRes.summary} · ${zh ? "点击在测试终端查看完整输出" : "Click to inspect output in test terminal"}`}
                            className="rounded px-1.5 py-0.5 text-right transition-colors hover:bg-accent cursor-pointer"
                          >
                            <div className="flex items-center justify-end gap-1.5 text-[11.5px] font-medium tabular-nums">
                              <StatusDot
                                tone={testRes.success ? "success" : "danger"}
                              />
                              <span
                                className={
                                  testRes.success
                                    ? "text-emerald-700 dark:text-emerald-300"
                                    : "text-red-600 dark:text-red-400"
                                }
                              >
                                {testRes.success
                                  ? `${testRes.latencyMs}ms`
                                  : t.dashboard.failed}
                              </span>
                            </div>
                            <div className="text-[10px] text-muted-foreground tabular-nums">
                              {testRes.success && testRes.authenticatedUser
                                ? `@${testRes.authenticatedUser} · `
                                : ""}
                              {formatRelativeTime(testRes.testedAt, zh)}
                            </div>
                          </button>
                        ) : testRes ? (
                          <div title={testRes.summary}>
                            <div className="flex items-center justify-end gap-1.5 text-[11.5px] font-medium tabular-nums">
                              <StatusDot
                                tone={testRes.success ? "success" : "danger"}
                              />
                              <span
                                className={
                                  testRes.success
                                    ? "text-emerald-700 dark:text-emerald-300"
                                    : "text-red-600 dark:text-red-400"
                                }
                              >
                                {testRes.success
                                  ? `${testRes.latencyMs}ms`
                                  : t.dashboard.failed}
                              </span>
                            </div>
                            <div className="text-[10px] text-muted-foreground tabular-nums">
                              {testRes.success && testRes.authenticatedUser
                                ? `@${testRes.authenticatedUser} · `
                                : ""}
                              {formatRelativeTime(testRes.testedAt, zh)}
                            </div>
                          </div>
                        ) : (
                          <span className="text-[11px] text-muted-foreground/70 whitespace-nowrap">
                            {t.dashboard.untested}
                          </span>
                        )}
                      </div>

                      <Button
                        variant="ghost"
                        size="icon-sm"
                        disabled={!pubKeyText}
                        aria-label={t.profiles.copyPub}
                        title={
                          pubKeyText
                            ? zh
                              ? "复制公钥 (.pub)"
                              : "Copy public key (.pub)"
                            : t.profiles.noPubKey
                        }
                        onClick={async () => {
                          if (!pubKeyText || !keyMeta) return;
                          try {
                            const livePub = await api.readPublicKey(keyMeta.id);
                            if (!livePub) {
                              await refreshKeys();
                              const fresh = useAppStore
                                .getState()
                                .keys.find((item) => item.id === keyMeta.id);
                              if (fresh?.hasPrivateKey) {
                                addToast(
                                  "warning",
                                  zh
                                    ? `未在磁盘找到 ~/.ssh/${keyMeta.filename}.pub，已跳转到密钥页以便一键恢复`
                                    : `~/.ssh/${keyMeta.filename}.pub not found on disk — jumped to SSH Keys to restore`,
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
                            if (livePub !== pubKeyText) {
                              void refreshKeys();
                            }
                            if (!ok) {
                              addToast("error", zh ? "复制失败，请重试" : "Failed to copy");
                              return;
                            }
                            setCopiedPubRow(rowKey);
                            addToast(
                              "success",
                              zh ? "已复制公钥 (.pub)" : "Copied public key (.pub)",
                            );
                            if (copyPubTimerRef.current !== null) {
                              window.clearTimeout(copyPubTimerRef.current);
                            }
                            copyPubTimerRef.current = window.setTimeout(() => {
                              copyPubTimerRef.current = null;
                              setCopiedPubRow((curr) => (curr === rowKey ? null : curr));
                            }, 1600);
                          } catch (err) {
                            addToast("error", parseBackendError(err).message);
                          }
                        }}
                      >
                        {isCopiedPub ? (
                          <Check className="h-3.5 w-3.5 text-emerald-600" />
                        ) : (
                          <Copy className="h-3.5 w-3.5" />
                        )}
                      </Button>

                      {ep && (
                        <Button
                          variant="outline"
                          size="xs"
                          disabled={busy || !targetHost || !p.enabled || !epSynced}
                          title={
                            !p.enabled
                              ? zh
                                ? "账号已停用，启用后可测试连接"
                                : "Enable profile to test connection"
                              : !epSynced
                                ? uncommittedTestTip
                                : undefined
                          }
                          onClick={() => void testEndpoint(p.id, ep.id, targetHost)}
                        >
                          {busy ? "..." : t.dashboard.testOne}
                        </Button>
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </Card>
      </section>

      {/* 3. Structured Environment Status Grid */}
      <section className="space-y-2">
        <div className="flex items-center justify-between px-1">
          <h2 className="text-[12.5px] font-semibold text-muted-foreground">
            {zh ? "本机环境" : "Environment"}
          </h2>
          <Button variant="ghost" size="xs" onClick={() => setPage("settings")}>
            {zh ? "工具路径设置" : "Configure"}
            <ArrowRight className="h-3 w-3" />
          </Button>
        </div>

        <Card className="overflow-hidden">
          {(() => {
            const hasNonGit = Boolean(discovery && discovery.nonGitHostCount > 0);
            return (
              <div
                className={cn(
                  "grid tabular-nums",
                  hasNonGit ? "grid-cols-2 lg:grid-cols-4" : "grid-cols-1 sm:grid-cols-3",
                )}
              >
                {/* Git */}
                <div
                  className={cn(
                    "px-5 py-3.5 border-border",
                    hasNonGit
                      ? "border-r border-b lg:border-b-0"
                      : "border-b sm:border-b-0 sm:border-r",
                  )}
                  title={
                    health?.gitAvailable
                      ? health.gitVersionSupported
                        ? zh
                          ? `Git ${health.gitVersion}（≥ 2.36，支持按远程仓库地址自动匹配）`
                          : `Git ${health.gitVersion} (≥ 2.36 supported)`
                        : zh
                          ? `Git ${health.gitVersion} 低于 2.36，建议升级`
                          : `Git ${health.gitVersion} is below 2.36`
                      : t.dashboard.gitMissing
                  }
                >
                  <div className="text-[11px] font-medium text-muted-foreground">Git</div>
                  <div className="mt-1.5 flex items-center justify-between gap-2">
                    <span
                      className={cn(
                        "font-mono text-[13.5px] font-medium truncate",
                        health?.gitAvailable
                          ? "text-foreground"
                          : "text-red-600 dark:text-red-400",
                      )}
                    >
                      {health?.gitAvailable ? health.gitVersion : zh ? "未检测到" : "Missing"}
                    </span>
                    {health?.gitAvailable && (
                      <Badge variant={health.gitVersionSupported ? "success" : "warning"}>
                        {health.gitVersionSupported
                          ? zh
                            ? "兼容"
                            : "Ready"
                          : zh
                            ? "建议升级"
                            : "Upgrade"}
                      </Badge>
                    )}
                  </div>
                </div>

                {/* OpenSSH */}
                <div
                  className={cn(
                    "px-5 py-3.5 border-border",
                    hasNonGit
                      ? "border-b lg:border-b-0 lg:border-r"
                      : "border-b sm:border-b-0 sm:border-r",
                  )}
                  title={health?.sshVersion ?? undefined}
                >
                  <div className="text-[11px] font-medium text-muted-foreground">OpenSSH</div>
                  <div className="mt-1.5 flex items-center justify-between gap-2">
                    <span
                      className={cn(
                        "font-mono text-[13.5px] font-medium truncate",
                        health?.sshAvailable
                          ? "text-foreground"
                          : "text-red-600 dark:text-red-400",
                      )}
                    >
                      {health?.sshAvailable
                        ? shortenSshVersion(health.sshVersion).replace(/^OpenSSH\s+/, "")
                        : zh
                          ? "未检测到"
                          : "Missing"}
                    </span>
                    {health?.sshAvailable && (
                      <Badge variant="success">{zh ? "可用" : "Ready"}</Badge>
                    )}
                  </div>
                </div>

                {/* ~/.ssh Directory Permissions */}
                <div
                  className={cn(
                    "px-5 py-3.5 border-border",
                    hasNonGit && "border-r",
                  )}
                  title={
                    health?.sshDirPermissionOk
                      ? zh
                        ? `仅当前用户可访问（${sshPermMode}）`
                        : `Owner-only access (${sshPermMode})`
                      : zh
                        ? `目录权限过宽（当前 ${sshPermMode}，建议 0700）`
                        : `Permissions too open (${sshPermMode}, expected 0700)`
                  }
                >
                  <div className="text-[11px] font-medium text-muted-foreground">
                    <span className="font-mono">~/.ssh</span> {zh ? "目录" : "dir"}
                  </div>
                  <div className="mt-1.5 flex items-center justify-between gap-2">
                    <span className="inline-flex items-center gap-2 text-[13px] font-medium text-foreground">
                      <StatusDot
                        tone={
                          health
                            ? health.sshDirPermissionOk
                              ? "success"
                              : "warning"
                            : "neutral"
                        }
                      />
                      <span>
                        {health
                          ? health.sshDirPermissionOk
                            ? zh
                              ? "权限安全"
                              : "Secure"
                            : zh
                              ? "权限过宽"
                              : "Too open"
                          : "—"}
                      </span>
                    </span>
                    {health && !health.sshDirPermissionOk && (
                      <Button
                        variant="subtle"
                        size="xs"
                        disabled={isReadOnly}
                        title={isReadOnly ? readOnlyTip : undefined}
                        onClick={() => void fixSshDir()}
                      >
                        {t.dashboard.fixNow}
                      </Button>
                    )}
                  </div>
                </div>

                {/* Non-Git preserved hosts (only when present) */}
                {hasNonGit && discovery && (
                  <button
                    type="button"
                    onClick={() => openSshHostsDrawer()}
                    className="group px-5 py-3.5 text-left transition-colors hover:bg-accent/55 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
                    title={
                      zh
                        ? "点击打开 SSH 主机抽屉，可随时迁入托管或管理 VPS / 服务器"
                        : "Open SSH Hosts drawer to inspect or adopt non-Git servers"
                    }
                  >
                    <div className="flex items-center justify-between gap-1 text-[11px] font-medium text-muted-foreground">
                      <span>{zh ? "非 Git 主机" : "Non-Git Hosts"}</span>
                      <ArrowUpRight className="h-3.5 w-3.5 opacity-45 -translate-y-0.5 transition-all group-hover:opacity-90 group-hover:translate-y-0" />
                    </div>
                    <div className="mt-1.5 flex items-baseline gap-1.5">
                      <span className="font-mono text-[13.5px] font-medium text-foreground">
                        {discovery.nonGitHostCount}
                      </span>
                      <span className="text-[11.5px] text-muted-foreground">
                        {zh ? "个已跳过保护" : "preserved"}
                      </span>
                    </div>
                  </button>
                )}
              </div>
            );
          })()}
        </Card>
      </section>
    </div>
  );
}
