import { useEffect, useMemo, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Copy,
  ExternalLink,
  KeyRound,
  Lock,
  Plus,
  RefreshCw,
  Search,
  ShieldCheck,
  Trash2,
  UserPlus,
  Wrench,
  X,
} from "lucide-react";
import { OverflowChipList } from "@/components/OverflowList";
import { PlatformIcon } from "@/components/PlatformIcon";
import { Badge, Button, Card, Input, Modal, SegmentedControl } from "@/components/ui";
import { api } from "@/lib/ipc";
import {
  PLATFORM_PRESETS,
  cn,
  copyToClipboard,
  openExternalUrl,
  parseBackendError,
} from "@/lib/utils";
import { useAppStore, useI18n } from "@/stores/appStore";
import type { SshKeyMeta } from "@/types/models";

const FILTER_AUTO_THRESHOLD = 5;

export function KeysPage({
  onOpenGenerate,
  onOpenRotate,
  onCreateProfileFromKey,
}: {
  onOpenGenerate: () => void;
  onOpenRotate: (key: SshKeyMeta) => void;
  onCreateProfileFromKey: (key: SshKeyMeta) => void;
}) {
  const { zh, t } = useI18n();
  const keys = useAppStore((s) => s.keys);
  const committed = useAppStore((s) => s.committedConfig);
  const draft = useAppStore((s) => s.draftConfig);
  const refreshKeys = useAppStore((s) => s.refreshKeys);
  const loadBootstrap = useAppStore((s) => s.loadBootstrap);
  const addToast = useAppStore((s) => s.addToast);
  const scanResult = useAppStore((s) => s.scanResult);
  const navigateToRepos = useAppStore((s) => s.navigateToRepos);
  const navigateToProfile = useAppStore((s) => s.navigateToProfile);
  const pendingFocusKeyId = useAppStore((s) => s.pendingFocusKeyId);
  const consumePendingFocusKey = useAppStore((s) => s.consumePendingFocusKey);

  const [highlightKeyId, setHighlightKeyId] = useState<string | null>(null);
  const [filterOpen, setFilterOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [statusFilter, setStatusFilter] = useState<"all" | "used" | "unused" | "unsafe">("all");

  const unsafeCount = useMemo(
    () => keys.filter((k) => k.hasPrivateKey && !k.permissionOk).length,
    [keys],
  );

  useEffect(() => {
    if (statusFilter === "unsafe" && unsafeCount === 0) {
      setStatusFilter("all");
    }
  }, [statusFilter, unsafeCount]);

  const resetFilters = () => {
    setSearchQuery("");
    setStatusFilter("all");
  };

  const hasActiveFilter = Boolean(searchQuery.trim() || statusFilter !== "all");
  const autoShowFilter = keys.length >= FILTER_AUTO_THRESHOLD;
  const showFilterBar = keys.length > 0 && (autoShowFilter || filterOpen || hasActiveFilter);

  const filteredKeys = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return keys.filter((k) => {
      if (statusFilter === "used" && k.referencedBy.length === 0) return false;
      if (statusFilter === "unused" && k.referencedBy.length > 0) return false;
      if (statusFilter === "unsafe" && !(k.hasPrivateKey && !k.permissionOk)) return false;
      if (!q) return true;
      const hay = [
        k.filename,
        k.displayPath,
        k.comment,
        k.algorithm,
        k.fingerprintSha256 ?? "",
        ...k.referencedBy.flatMap((r) => [r.profileName, r.endpointLabel]),
      ]
        .join(" ")
        .toLowerCase();
      return hay.includes(q);
    });
  }, [keys, searchQuery, statusFilter]);

  useEffect(() => {
    if (!pendingFocusKeyId) return;
    const targetId = consumePendingFocusKey();
    if (!targetId) return;
    setSearchQuery("");
    setStatusFilter("all");
    setExpanded((prev) => ({ ...prev, [targetId]: true }));
    setHighlightKeyId(targetId);
    const raf = window.requestAnimationFrame(() => {
      document
        .querySelector<HTMLElement>(`[data-key-id="${CSS.escape(targetId)}"]`)
        ?.scrollIntoView({ behavior: "smooth", block: "center" });
    });
    const timer = window.setTimeout(() => {
      setHighlightKeyId((curr) => (curr === targetId ? null : curr));
    }, 2400);
    return () => {
      window.cancelAnimationFrame(raf);
      window.clearTimeout(timer);
    };
  }, [pendingFocusKeyId, consumePendingFocusKey]);

  const isReadOnly = committed.protectionMode === "read_only";
  const readOnlyTip = zh
    ? "当前处于只读模式，请先前往设置页切换防串号模式"
    : "Read-only mode active; switch guard mode in Settings";

  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  const [fixingId, setFixingId] = useState<string | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<SshKeyMeta | null>(null);
  const [confirmName, setConfirmName] = useState("");
  const [deleting, setDeleting] = useState(false);
  const [customUrlOpen, setCustomUrlOpen] = useState(false);
  const [customUrlInput, setCustomUrlInput] = useState("https://");
  const [customUrlError, setCustomUrlError] = useState<string | null>(null);

  const handleOpenPlatformUrl = async (raw: string) => {
    try {
      await openExternalUrl(raw);
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    }
  };

  const handleSubmitCustomUrl = async () => {
    const trimmed = customUrlInput.trim();
    let parsed: URL;
    try {
      parsed = new URL(trimmed);
    } catch {
      setCustomUrlError(
        zh ? "请输入完整的 http:// 或 https:// 网址" : "Enter a valid http:// or https:// URL",
      );
      return;
    }
    if ((parsed.protocol !== "http:" && parsed.protocol !== "https:") || !parsed.hostname) {
      setCustomUrlError(
        zh ? "仅支持 http:// 或 https:// 协议的有效域名" : "Only http:// or https:// URLs with a host are allowed",
      );
      return;
    }
    setCustomUrlError(null);
    setCustomUrlOpen(false);
    await handleOpenPlatformUrl(parsed.toString());
  };

  const handleCopyPub = async (k: SshKeyMeta) => {
    if (!k.publicKeyText) {
      addToast("warning", t.keys.noPubContent);
      return;
    }
    const ok = await copyToClipboard(k.publicKeyText);
    addToast(
      ok ? "success" : "error",
      ok
        ? `${t.common.copied}: ${k.filename}.pub`
        : zh
          ? "复制失败，请重试"
          : "Failed to copy to clipboard",
    );
  };

  const handleFixPerm = async (k: SshKeyMeta) => {
    setFixingId(k.id);
    try {
      await api.fixKeyPermissions(k.id);
      await loadBootstrap({ preserveDraft: true });
      addToast(
        "success",
        zh ? `已修复 ${k.filename} 权限` : `Fixed permissions on ${k.filename}`,
      );
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    } finally {
      setFixingId(null);
    }
  };

  const handleDelete = async () => {
    if (!deleteTarget) return;
    setDeleting(true);
    try {
      await api.deleteKey(deleteTarget.id, confirmName.trim(), draft);
      await refreshKeys();
      addToast(
        "success",
        zh
          ? `已将 ${deleteTarget.filename} 移至系统回收站`
          : `Moved ${deleteTarget.filename} to Trash`,
      );
      setDeleteTarget(null);
      setConfirmName("");
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    } finally {
      setDeleting(false);
    }
  };

  return (
    <div className="space-y-5">
      {/* Header */}
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1">
          <h1 className="text-[21px] font-semibold tracking-[-0.025em]">{t.keys.title}</h1>
          <p className="mt-0.5 text-[12.5px] text-muted-foreground">{t.keys.subtitle}</p>
        </div>
        <div className="flex flex-wrap items-center gap-2 shrink-0">
          <Badge variant="success" className="py-1 px-2.5">
            <ShieldCheck className="h-3.5 w-3.5" />
            {t.keys.privateZeroNotice}
          </Badge>
          {keys.length > 0 && !autoShowFilter && (
            <Button
              variant={showFilterBar ? "secondary" : "outline"}
              size="icon"
              aria-label={zh ? "搜索与筛选密钥" : "Search & filter keys"}
              title={zh ? "搜索与筛选密钥" : "Search & filter keys"}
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
            disabled={isReadOnly}
            title={isReadOnly ? readOnlyTip : undefined}
            onClick={onOpenGenerate}
          >
            <Plus className="h-3.5 w-3.5" />
            {t.keys.generateBtn}
          </Button>
        </div>
      </div>

      {showFilterBar && (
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
                  ? "搜索文件名、邮箱备注、算法或关联账号..."
                  : "Search filename, comment, algorithm, or profile..."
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
          <SegmentedControl<"all" | "used" | "unused" | "unsafe">
            size="sm"
            value={statusFilter}
            onChange={setStatusFilter}
            options={[
              { value: "all", label: t.common.all },
              { value: "used", label: zh ? "已关联" : "In use" },
              { value: "unused", label: zh ? "未关联" : "Unused" },
              ...(unsafeCount > 0
                ? [{ value: "unsafe" as const, label: zh ? "权限异常" : "Unsafe", badge: unsafeCount }]
                : []),
            ]}
          />
          {hasActiveFilter && (
            <Button variant="ghost" size="xs" onClick={resetFilters}>
              {zh ? "重置" : "Reset"}
            </Button>
          )}
        </div>
      )}

      {keys.length === 0 ? (
        <Card className="empty-grid px-6 py-16 text-center">
          <div className="mx-auto mb-3.5 flex h-11 w-11 items-center justify-center rounded-[11px] border border-border bg-card surface-control">
            <KeyRound className="h-5 w-5 text-muted-foreground" />
          </div>
          <h2 className="text-[14.5px] font-semibold">{t.keys.emptyTitle}</h2>
          <p className="mt-1 text-[12.5px] text-muted-foreground">{t.keys.emptyDesc}</p>
          <Button
            className="mt-5"
            disabled={isReadOnly}
            title={isReadOnly ? readOnlyTip : undefined}
            onClick={onOpenGenerate}
          >
            <Plus className="h-3.5 w-3.5" />
            {t.keys.generateBtn}
          </Button>
        </Card>
      ) : filteredKeys.length === 0 ? (
        <Card className="px-6 py-12 text-center">
          <p className="text-[13px] text-muted-foreground">
            {zh ? "没有匹配的 SSH 密钥" : "No matching SSH keys"}
          </p>
          <Button variant="outline" size="xs" className="mt-3" onClick={resetFilters}>
            {zh ? "清除筛选" : "Clear filters"}
          </Button>
        </Card>
      ) : (
        <div className="space-y-3">
          {filteredKeys.map((k) => {
            const isOpen = Boolean(expanded[k.id]);
            const inUse = k.referencedBy.length > 0;
            return (
              <Card
                key={k.id}
                data-key-id={k.id}
                className={cn(
                  "overflow-hidden transition-shadow",
                  highlightKeyId === k.id && "card-focus-highlight",
                )}
              >
                <div className="p-4">
                  <div className="flex items-start gap-2.5">
                    <button
                      type="button"
                      aria-expanded={isOpen}
                      aria-label={isOpen ? (zh ? "收起公钥详情" : "Collapse key details") : (zh ? "展开公钥详情" : "Expand key details")}
                      onClick={() =>
                        setExpanded((prev) => ({ ...prev, [k.id]: !prev[k.id] }))
                      }
                      className="mt-0.5 shrink-0 rounded p-1 text-muted-foreground hover:bg-accent hover:text-foreground cursor-pointer"
                    >
                      {isOpen ? (
                        <ChevronDown className="h-4 w-4" />
                      ) : (
                        <ChevronRight className="h-4 w-4" />
                      )}
                    </button>

                    <div className="min-w-0 flex-1 space-y-1.5">
                      {/* Top row: key filename + badges (left) | actions pinned top-right */}
                      <div className="flex items-start justify-between gap-3">
                        <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2 pt-0.5">
                          <span
                            className="font-mono text-[13.5px] font-semibold truncate max-w-full"
                            title={k.filename}
                          >
                            {k.filename}
                          </span>
                          <Badge variant="outline" className="font-mono uppercase">
                            {k.algorithm}
                            {k.bits ? ` · ${k.bits}` : ""}
                          </Badge>
                          {!k.hasPrivateKey && <Badge variant="info">{t.keys.pubOnly}</Badge>}
                          {k.hasPrivateKey && (
                            <Badge
                              variant={k.permissionOk ? "success" : "destructive"}
                              title={
                                k.permissionOk
                                  ? zh
                                    ? `私钥文件权限安全（${k.permissionMode}，仅当前用户可读写），符合 OpenSSH 要求`
                                    : `Private key permission is secure (${k.permissionMode}, owner-only)`
                                  : zh
                                    ? `当前权限为 ${k.permissionMode}，其他用户可能读取，OpenSSH 会拒绝使用；点击「修复权限」可改为仅自己可读写（0600）`
                                    : `Permission is too open (${k.permissionMode}) and OpenSSH may reject this key; click Fix Permissions to set 0600`
                              }
                            >
                              {k.permissionOk ? (
                                <CheckCircle2 className="h-3 w-3" />
                              ) : (
                                <AlertTriangle className="h-3 w-3" />
                              )}
                              <span>
                                {k.permissionOk
                                  ? zh
                                    ? "权限安全"
                                    : "Perm OK"
                                  : zh
                                    ? "权限过宽"
                                    : "Perm Too Open"}
                              </span>
                            </Badge>
                          )}
                          {k.hasPassphrase === true && (
                            <Badge variant="outline">
                              <Lock className="h-3 w-3" />
                              {t.keys.passYes}
                            </Badge>
                          )}
                          {k.inSshAgent && (
                            <Badge variant="info">{t.keys.agentLoaded}</Badge>
                          )}
                          {scanResult && (scanResult.keyRepoCounts[k.id] ?? 0) > 0 && (
                            <button
                              type="button"
                              onClick={() => navigateToRepos({ keyId: k.id })}
                              className="cursor-pointer"
                            >
                              <Badge variant="outline" className="hover:border-foreground/30 transition-colors">
                                <span className="font-mono">
                                  {scanResult.keyRepoCounts[k.id]}
                                </span>{" "}
                                {t.profiles.reposCount}
                              </Badge>
                            </button>
                          )}
                          {!inUse && <Badge variant="outline">{t.keys.orphanKey}</Badge>}
                        </div>

                        {/* Key actions — always pinned top-right */}
                        <div className="flex shrink-0 items-center gap-1.5">
                          {!k.permissionOk && k.hasPrivateKey && (
                            <Button
                              variant="subtle"
                              size="xs"
                              disabled={isReadOnly || fixingId === k.id}
                              title={isReadOnly ? readOnlyTip : undefined}
                              onClick={() => void handleFixPerm(k)}
                            >
                              <Wrench className="h-3 w-3" />
                              {fixingId === k.id ? "..." : t.keys.fixPerm}
                            </Button>
                          )}
                          <Button
                            variant="outline"
                            size="xs"
                            disabled={!k.publicKeyText}
                            title={!k.publicKeyText ? t.keys.noPubContent : undefined}
                            onClick={() => void handleCopyPub(k)}
                          >
                            <Copy className="h-3 w-3" />
                            {t.keys.copyPub}
                          </Button>
                          {inUse ? (
                            <Button
                              variant="outline"
                              size="xs"
                              disabled={isReadOnly}
                              title={isReadOnly ? readOnlyTip : undefined}
                              onClick={() => onOpenRotate(k)}
                            >
                              <RefreshCw className="h-3 w-3" />
                              {t.keys.rotateKey}
                            </Button>
                          ) : k.hasPrivateKey ? (
                            <Button
                              variant="outline"
                              size="xs"
                              disabled={isReadOnly}
                              title={isReadOnly ? readOnlyTip : undefined}
                              onClick={() => onCreateProfileFromKey(k)}
                            >
                              <UserPlus className="h-3 w-3" />
                              {zh ? "关联账号" : "Link Profile"}
                            </Button>
                          ) : null}
                          <Button
                            variant="ghost"
                            size="icon-sm"
                            disabled={isReadOnly}
                            className={cn(
                              inUse
                                ? "text-muted-foreground/55 enabled:hover:text-amber-600"
                                : "text-muted-foreground enabled:hover:text-red-500",
                            )}
                            onClick={() => {
                              setDeleteTarget(k);
                              setConfirmName("");
                            }}
                            aria-label={t.common.delete}
                            title={
                              isReadOnly
                                ? readOnlyTip
                                : inUse
                                  ? zh
                                    ? "此密钥正被账号引用，点击查看详情（受保护无法直接删除）"
                                    : "Referenced by profile(s) — click to inspect protection"
                                  : t.common.delete
                            }
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                          </Button>
                        </div>
                      </div>

                      <div className="flex flex-wrap items-center gap-x-4 gap-y-0.5 text-[11.5px] text-muted-foreground">
                        <span className="font-mono break-all">{k.displayPath}</span>
                        {k.comment && (
                          <span className="font-mono text-foreground/80 break-all">{k.comment}</span>
                        )}
                      </div>

                      {k.fingerprintSha256 && (
                        <div
                          className="font-mono text-[11px] text-muted-foreground/80 truncate"
                          title={k.fingerprintSha256}
                        >
                          {k.fingerprintSha256}
                        </div>
                      )}

                      {inUse && (
                        <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                          <span className="shrink-0 text-[11px] text-muted-foreground">
                            {t.keys.referencedBy}:
                          </span>
                          <OverflowChipList
                            items={k.referencedBy}
                            maxVisible={3}
                            getHiddenLabel={(ref) => `${ref.profileName} (${ref.endpointLabel})`}
                            renderItem={(ref) => {
                              const exists = draft.profiles.some((p) => p.id === ref.profileId);
                              return exists ? (
                                <button
                                  key={`${ref.profileId}-${ref.endpointId}`}
                                  type="button"
                                  onClick={() => navigateToProfile(ref.profileId)}
                                  title={`${ref.profileName} (${ref.endpointLabel}) · ${zh ? "点击跳转到账号档案定位" : "View in Profiles"}`}
                                  className="inline-flex max-w-full items-center gap-1.5 rounded-full border border-border bg-muted/60 px-2 py-0.5 text-[11px] hover:border-foreground/35 hover:bg-accent cursor-pointer transition-colors"
                                >
                                  <span
                                    className="h-1.5 w-1.5 shrink-0 rounded-full"
                                    style={{ backgroundColor: ref.profileColor }}
                                  />
                                  <span className="truncate max-w-[140px] font-medium">
                                    {ref.profileName}
                                  </span>
                                  <span className="truncate max-w-[180px] font-mono text-[10.5px] text-muted-foreground">
                                    {ref.endpointLabel}
                                  </span>
                                </button>
                              ) : (
                                <span
                                  key={`${ref.profileId}-${ref.endpointId}`}
                                  className="inline-flex max-w-full items-center gap-1.5 rounded-full border border-border bg-muted/60 px-2 py-0.5 text-[11px]"
                                >
                                  <span
                                    className="h-1.5 w-1.5 shrink-0 rounded-full"
                                    style={{ backgroundColor: ref.profileColor }}
                                  />
                                  <span className="truncate max-w-[140px] font-medium" title={ref.profileName}>
                                    {ref.profileName}
                                  </span>
                                  <span className="truncate max-w-[180px] font-mono text-[10.5px] text-muted-foreground">
                                    {ref.endpointLabel}
                                  </span>
                                </span>
                              );
                            }}
                          />
                        </div>
                      )}
                    </div>
                  </div>
                </div>

                {/* Expanded details: public key text + quick platform upload links */}
                {isOpen && (
                  <div className="border-t border-border bg-muted/25 px-4 py-3 space-y-3">
                    <div>
                      <div className="mb-1 text-[11px] font-medium text-muted-foreground">
                        {k.filename}.pub
                      </div>
                      {k.publicKeyText ? (
                        <pre className="overflow-x-auto rounded-md border border-border bg-card p-2.5 font-mono text-[11px] text-foreground/90 select-all">
                          {k.publicKeyText}
                        </pre>
                      ) : (
                        <p className="text-[11.5px] text-muted-foreground">{t.keys.noPubContent}</p>
                      )}
                    </div>

                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="text-[11px] text-muted-foreground mr-1">
                        {t.keys.openPlatform}:
                      </span>
                      {(["github", "gitlab", "gitee", "bitbucket"] as const).map((pk) => (
                        <Button
                          key={pk}
                          variant="outline"
                          size="xs"
                          onClick={() => void handleOpenPlatformUrl(PLATFORM_PRESETS[pk].keySettingsUrl)}
                        >
                          <PlatformIcon platform={pk} className="h-3 w-3 opacity-80" />
                          {PLATFORM_PRESETS[pk].label}
                          <ExternalLink className="h-2.5 w-2.5 opacity-55" />
                        </Button>
                      ))}
                      <Button
                        variant="ghost"
                        size="xs"
                        onClick={() => {
                          setCustomUrlInput("https://");
                          setCustomUrlError(null);
                          setCustomUrlOpen(true);
                        }}
                      >
                        {zh ? "自定义地址" : "Custom URL"}
                        <ExternalLink className="h-2.5 w-2.5 opacity-60" />
                      </Button>
                    </div>

                    <div className="text-[11px] text-muted-foreground">
                      {t.keys.permission}
                      {zh ? "：" : ": "}
                      {!k.hasPrivateKey
                        ? zh
                          ? "仅公钥文件，无需校验私钥权限"
                          : "Public key only — no private key permission check required"
                        : k.permissionOk
                          ? zh
                            ? `仅当前用户可读写（${k.permissionMode}）`
                            : `Owner-only (${k.permissionMode})`
                          : zh
                            ? `权限过宽（${k.permissionMode}，需修复为 0600）`
                            : `Too open (${k.permissionMode}, expected 0600)`}
                    </div>
                  </div>
                )}
              </Card>
            );
          })}
        </div>
      )}

      {/* Custom Platform SSH Settings URL Modal (replaces unsupported WKWebView window.prompt) */}
      <Modal
        open={customUrlOpen}
        onClose={() => setCustomUrlOpen(false)}
        title={zh ? "打开自建平台 SSH 密钥设置页" : "Open Self-Hosted SSH Key Settings"}
        widthClass="max-w-md"
        footer={
          <>
            <span />
            <div className="flex items-center gap-2">
              <Button variant="outline" size="sm" onClick={() => setCustomUrlOpen(false)}>
                {t.common.cancel}
              </Button>
              <Button size="sm" onClick={() => void handleSubmitCustomUrl()}>
                <ExternalLink className="h-3.5 w-3.5" />
                {zh ? "浏览器打开" : "Open"}
              </Button>
            </div>
          </>
        }
      >
        <div className="space-y-2">
          <p className="text-[12px] text-muted-foreground">
            {zh
              ? "输入自建 Git 平台的 SSH 公钥管理页面地址（如 https://git.example.com/-/user_settings/ssh_keys）："
              : "Enter your self-hosted Git platform's SSH key settings URL:"}
          </p>
          <Input
            autoFocus
            className="font-mono text-[12px]"
            value={customUrlInput}
            placeholder="https://git.example.com/-/user_settings/ssh_keys"
            onChange={(e) => {
              setCustomUrlInput(e.target.value);
              if (customUrlError) setCustomUrlError(null);
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") void handleSubmitCustomUrl();
            }}
          />
          {customUrlError && (
            <p className="text-[11.5px] text-red-600 dark:text-red-400">{customUrlError}</p>
          )}
        </div>
      </Modal>

      {/* Protected Delete Modal */}
      <Modal
        open={Boolean(deleteTarget)}
        onClose={deleting ? undefined : () => setDeleteTarget(null)}
        title={t.keys.deleteTitle}
        subtitle={deleteTarget?.displayPath}
        widthClass="max-w-md"
        footer={
          <>
            <span />
            <div className="flex items-center gap-2">
              <Button
                variant="outline"
                size="sm"
                disabled={deleting}
                onClick={() => setDeleteTarget(null)}
              >
                {t.common.cancel}
              </Button>
              {deleteTarget && deleteTarget.referencedBy.length === 0 && (
                <Button
                  variant="destructive"
                  size="sm"
                  disabled={deleting || confirmName.trim() !== deleteTarget.filename}
                  title={
                    confirmName.trim() !== deleteTarget.filename
                      ? zh
                        ? "请先输入完整密钥文件名以确认"
                        : "Type the exact filename to confirm"
                      : undefined
                  }
                  onClick={() => void handleDelete()}
                >
                  <Trash2 className="h-3.5 w-3.5" />
                  {deleting ? t.common.loading : t.keys.deleteSubmit}
                </Button>
              )}
            </div>
          </>
        }
      >
        {deleteTarget && deleteTarget.referencedBy.length > 0 ? (
          <div className="space-y-3 text-[12.5px]">
            <div className="flex items-start gap-2 rounded-lg border border-amber-500/35 bg-amber-500/10 p-3 text-amber-800 dark:text-amber-300">
              <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
              <span>{t.keys.deleteInUse}</span>
            </div>
            <ul className="max-h-48 space-y-1.5 overflow-y-auto pl-1 pr-1">
              {deleteTarget.referencedBy.map((ref) => {
                const exists = draft.profiles.some((p) => p.id === ref.profileId);
                return (
                  <li key={`${ref.profileId}-${ref.endpointId}`}>
                    {exists ? (
                      <button
                        type="button"
                        onClick={() => {
                          setDeleteTarget(null);
                          navigateToProfile(ref.profileId);
                        }}
                        title={zh ? "跳转到该账号解除引用" : "Go to profile to unlink"}
                        className="flex w-full items-center justify-between gap-2 min-w-0 rounded-md border border-border bg-muted/40 px-2.5 py-1.5 text-left text-[12px] hover:border-foreground/30 hover:bg-accent cursor-pointer transition-colors"
                      >
                        <span className="flex items-center gap-2 min-w-0">
                          <span
                            className="h-2.5 w-2.5 shrink-0 rounded-full"
                            style={{ backgroundColor: ref.profileColor }}
                          />
                          <span className="font-medium truncate max-w-[140px]">{ref.profileName}</span>
                          <span className="font-mono text-[11px] text-muted-foreground truncate min-w-0">
                            ({ref.endpointLabel})
                          </span>
                        </span>
                        <ChevronRight className="h-3.5 w-3.5 shrink-0 text-muted-foreground/60" />
                      </button>
                    ) : (
                      <div className="flex items-center gap-2 min-w-0 rounded-md border border-border bg-muted/40 px-2.5 py-1.5 text-[12px]">
                        <span
                          className="h-2.5 w-2.5 shrink-0 rounded-full"
                          style={{ backgroundColor: ref.profileColor }}
                        />
                        <span className="font-medium truncate max-w-[140px]">{ref.profileName}</span>
                        <span className="font-mono text-[11px] text-muted-foreground truncate min-w-0">
                          ({ref.endpointLabel})
                        </span>
                      </div>
                    )}
                  </li>
                );
              })}
            </ul>
          </div>
        ) : deleteTarget ? (
          <div className="space-y-3 text-[12.5px]">
            <p className="text-muted-foreground">{t.keys.deletePrompt}</p>
            <div className="rounded border border-border bg-muted/40 px-2.5 py-1.5 font-mono text-[12px] font-semibold break-all">
              {deleteTarget.filename}
            </div>
            <Input
              autoFocus
              className="font-mono"
              value={confirmName}
              placeholder={deleteTarget.filename}
              onChange={(e) => setConfirmName(e.target.value)}
              onKeyDown={(e) => {
                if (
                  e.key === "Enter" &&
                  !deleting &&
                  confirmName.trim() === deleteTarget.filename
                ) {
                  void handleDelete();
                }
              }}
            />
          </div>
        ) : null}
      </Modal>
    </div>
  );
}
