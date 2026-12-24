import { useEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  ArrowLeftRight,
  Compass,
  Copy,
  Download,
  FileDiff as FileDiffIcon,
  FolderGit2,
  KeyRound,
  LayoutDashboard,
  Plus,
  RefreshCw,
  Search,
  Server,
  Settings,
  Terminal,
  Users,
} from "lucide-react";
import { Modal } from "@/components/ui";
import { api } from "@/lib/ipc";
import { cn, copyToClipboard, parseBackendError } from "@/lib/utils";
import { useAppStore, useI18n } from "@/stores/appStore";
import type { NavPage } from "@/types/models";

interface PaletteItem {
  id: string;
  group: "actions" | "pages" | "profiles" | "hosts" | "keys";
  title: string;
  subtitle?: string;
  keywords: string;
  shortcut?: string;
  color?: string;
  icon: React.ComponentType<{ className?: string }>;
  onRun: () => void;
}

export function CommandPalette({
  open,
  onClose,
  onCreateProfile,
  onNewKey,
  onTriggerRefresh,
}: {
  open: boolean;
  onClose: () => void;
  onCreateProfile: () => void;
  onNewKey: () => void;
  onTriggerRefresh: () => void;
}) {
  const { zh, t } = useI18n();
  const health = useAppStore((s) => s.health);
  const committed = useAppStore((s) => s.committedConfig);
  const draft = useAppStore((s) => s.draftConfig);
  const keys = useAppStore((s) => s.keys);
  const setPage = useAppStore((s) => s.setPage);
  const navigateToProfile = useAppStore((s) => s.navigateToProfile);
  const navigateToKey = useAppStore((s) => s.navigateToKey);
  const openSshHostsDrawer = useAppStore((s) => s.openSshHostsDrawer);
  const setShowCloneModal = useAppStore((s) => s.setShowCloneModal);
  const setShowWizard = useAppStore((s) => s.setShowWizard);
  const loadBootstrap = useAppStore((s) => s.loadBootstrap);
  const refreshKeys = useAppStore((s) => s.refreshKeys);
  const testAllEndpoints = useAppStore((s) => s.testAllEndpoints);
  const addToast = useAppStore((s) => s.addToast);

  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);
  const listRef = useRef<HTMLDivElement>(null);

  const isMac = health?.os === "macos" || (!health && navigator.platform.includes("Mac"));
  const modKey = isMac ? "⌘" : "Ctrl+";
  const isReadOnly = committed.protectionMode === "read_only";

  useEffect(() => {
    if (open) {
      setQuery("");
      setActiveIndex(0);
    }
  }, [open]);

  const allItems = useMemo<PaletteItem[]>(() => {
    const items: PaletteItem[] = [];

    const run = (fn: () => void) => () => {
      onClose();
      fn();
    };

    // Quick actions
    items.push(
      {
        id: "act-ssh-hosts",
        group: "actions",
        title: zh ? "打开 SSH 主机面板（VPS / 服务器）" : "Open SSH Hosts (VPS / Servers)",
        subtitle:
          (draft.sshHosts ?? []).length > 0
            ? zh
              ? `${(draft.sshHosts ?? []).length} 台已托管主机`
              : `${(draft.sshHosts ?? []).length} managed host(s)`
            : undefined,
        keywords: "ssh hosts vps server linux terminal drawer 主机 服务器",
        icon: Server,
        onRun: run(() => openSshHostsDrawer()),
      },
      {
        id: "act-clone",
        group: "actions",
        title: t.repos.smartClone,
        subtitle: zh ? "自动改写别名并克隆仓库" : "Auto-rewrite SSH alias & clone repo",
        keywords: "smart clone git download 智能克隆",
        icon: Download,
        onRun: run(() => setShowCloneModal(true)),
      },
    );

    if (!isReadOnly) {
      items.push(
        {
          id: "act-new-profile",
          group: "actions",
          title: t.profiles.newProfile,
          subtitle: zh ? "创建新的 Git 身份与 SSH 路由" : "Create a new Git profile & SSH route",
          keywords: "new create profile account 新建账号 档案",
          icon: Plus,
          onRun: run(onCreateProfile),
        },
        {
          id: "act-new-key",
          group: "actions",
          title: t.keys.generateBtn,
          subtitle: zh ? "在 ~/.ssh/ 生成 ED25519 / RSA 密钥对" : "Generate a new SSH key pair in ~/.ssh/",
          keywords: "new generate ssh key ed25519 rsa 新建密钥",
          icon: KeyRound,
          onRun: run(onNewKey),
        },
      );
    }

    if (committed.profiles.some((p) => p.enabled)) {
      items.push({
        id: "act-test-all",
        group: "actions",
        title: t.dashboard.testAll,
        subtitle: zh ? "并发验证所有已启用 Git SSH 连接" : "Test all enabled Git SSH endpoints",
        keywords: "test all ssh connection verify 连通性 测试全部",
        icon: Activity,
        onRun: run(() => void testAllEndpoints()),
      });
    }

    items.push(
      {
        id: "act-refresh",
        group: "actions",
        title: t.topbar.refresh,
        keywords: "refresh reload sync bootstrap 刷新 重载",
        shortcut: `${modKey}R`,
        icon: RefreshCw,
        onRun: run(onTriggerRefresh),
      },
      {
        id: "act-wizard",
        group: "actions",
        title: t.topbar.wizard,
        keywords: "onboarding import wizard 导入 向导",
        icon: Compass,
        onRun: run(() => {
          setShowWizard(true);
          void loadBootstrap({ preserveDraft: true });
        }),
      },
    );

    // Pages
    const navPages: Array<{
      id: NavPage;
      label: string;
      icon: React.ComponentType<{ className?: string }>;
      idx: number;
      kw: string;
    }> = [
      { id: "dashboard", label: t.nav.dashboard, icon: LayoutDashboard, idx: 1, kw: "dashboard overview home 总览 首页" },
      { id: "profiles", label: t.nav.profiles, icon: Users, idx: 2, kw: "profiles accounts identity 账号 档案" },
      { id: "keys", label: t.nav.keys, icon: KeyRound, idx: 3, kw: "keys ssh pub 密钥 公钥" },
      { id: "rules", label: t.nav.rules, icon: ArrowLeftRight, idx: 4, kw: "rules routing includeif flow 路由 规则 链路" },
      { id: "repos", label: t.nav.repos, icon: FolderGit2, idx: 5, kw: "repos repositories scan 本地 仓库" },
      { id: "config", label: t.nav.config, icon: FileDiffIcon, idx: 6, kw: "config diff backup snapshots 配置 备份 快照" },
      { id: "settings", label: t.nav.settings, icon: Settings, idx: 7, kw: "settings theme language guard update 设置 主题 语言" },
    ];
    for (const p of navPages) {
      items.push({
        id: `page-${p.id}`,
        group: "pages",
        title: p.label,
        keywords: `${p.label} ${p.kw}`,
        shortcut: `${modKey}${p.idx}`,
        icon: p.icon,
        onRun: run(() => setPage(p.id)),
      });
    }

    // Profiles
    for (const p of draft.profiles) {
      items.push({
        id: `prof-${p.id}`,
        group: "profiles",
        title: p.name,
        subtitle: `${p.gitUserName} · ${p.gitUserEmail}`,
        color: p.color,
        keywords: `${p.name} ${p.id} ${p.gitUserName} ${p.gitUserEmail} ${p.endpoints.map((e) => `${e.hostname} ${e.aliases.join(" ")}`).join(" ")}`,
        icon: Users,
        onRun: run(() => navigateToProfile(p.id)),
      });
    }

    // SSH Hosts
    for (const h of draft.sshHosts ?? []) {
      const committedMatch = (committed.sshHosts ?? []).find((ch) => ch.id === h.id && ch.enabled);
      items.push({
        id: `host-open-${h.id}`,
        group: "hosts",
        title: `${h.name || h.alias} (ssh ${h.alias})`,
        subtitle: `${h.user || "root"}@${h.hostname}${h.port !== 22 ? `:${h.port}` : ""}`,
        keywords: `ssh host ${h.name} ${h.alias} ${h.hostname} ${h.user} ${h.notes ?? ""}`,
        icon: Server,
        onRun: run(() => openSshHostsDrawer({ focusHostId: h.id })),
      });
      if (h.enabled && committedMatch) {
        items.push({
          id: `host-term-${h.id}`,
          group: "hosts",
          title: zh ? `终端连接 ${h.name || h.alias}` : `Connect Terminal: ${h.name || h.alias}`,
          subtitle: `ssh ${h.alias}`,
          keywords: `connect terminal ssh ${h.name} ${h.alias} ${h.hostname} 连接 终端`,
          icon: Terminal,
          onRun: run(() => {
            void api
              .openSshHostTerminal(h.id)
              .then(() =>
                addToast(
                  "info",
                  zh ? `已在终端打开 ssh ${h.alias}` : `Opened terminal for ssh ${h.alias}`,
                ),
              )
              .catch((err) => addToast("error", parseBackendError(err).message));
          }),
        });
      }
    }

    // Keys (copy .pub or inspect)
    for (const k of keys) {
      if (k.publicKeyText) {
        items.push({
          id: `key-copy-${k.id}`,
          group: "keys",
          title: zh ? `复制公钥：${k.filename}.pub` : `Copy .pub: ${k.filename}.pub`,
          subtitle: k.comment || k.displayPath,
          keywords: `copy pub public key ${k.filename} ${k.comment} ${k.algorithm} 复制 公钥`,
          icon: Copy,
          onRun: run(() => {
            void api
              .readPublicKey(k.id)
              .then(async (live) => {
                if (!live) {
                  await refreshKeys();
                  const fresh = useAppStore.getState().keys.find((item) => item.id === k.id);
                  if (fresh?.hasPrivateKey) {
                    addToast(
                      "warning",
                      zh
                        ? `未在磁盘找到 ~/.ssh/${k.filename}.pub，已跳转到密钥页以便一键恢复`
                        : `~/.ssh/${k.filename}.pub not found on disk — jumped to SSH Keys to restore`,
                    );
                    navigateToKey(fresh.id);
                  } else {
                    addToast(
                      "warning",
                      zh
                        ? `未在磁盘找到 ~/.ssh/${k.filename}.pub，已刷新密钥列表`
                        : `~/.ssh/${k.filename}.pub not found on disk; key list refreshed`,
                    );
                  }
                  return;
                }
                const ok = await copyToClipboard(live);
                if (live !== k.publicKeyText) {
                  void refreshKeys();
                }
                addToast(
                  ok ? "success" : "error",
                  ok ? `${t.common.copied}: ${k.filename}.pub` : zh ? "复制失败" : "Copy failed",
                );
              })
              .catch((err) => addToast("error", parseBackendError(err).message));
          }),
        });
      }
      items.push({
        id: `key-open-${k.id}`,
        group: "keys",
        title: k.filename,
        subtitle: `${k.algorithm.toUpperCase()} · ${k.displayPath}`,
        keywords: `key ssh ${k.filename} ${k.comment} ${k.algorithm} ${k.displayPath}`,
        icon: KeyRound,
        onRun: run(() => navigateToKey(k.id)),
      });
    }

    return items;
  }, [
    zh,
    t,
    draft.profiles,
    draft.sshHosts,
    committed.profiles,
    committed.sshHosts,
    keys,
    isReadOnly,
    modKey,
    onClose,
    onCreateProfile,
    onNewKey,
    onTriggerRefresh,
    setPage,
    navigateToProfile,
    navigateToKey,
    openSshHostsDrawer,
    setShowCloneModal,
    setShowWizard,
    loadBootstrap,
    refreshKeys,
    testAllEndpoints,
    addToast,
  ]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) {
      // Show top actions + pages + up to 4 profiles/hosts cleanly before typing
      return allItems.filter(
        (it) =>
          it.group === "actions" ||
          it.group === "pages" ||
          it.id.startsWith("prof-") ||
          it.id.startsWith("host-open-"),
      );
    }
    const tokens = q.split(/\s+/).filter(Boolean);
    return allItems.filter((it) => {
      const hay = `${it.title} ${it.subtitle ?? ""} ${it.keywords}`.toLowerCase();
      return tokens.every((tok) => hay.includes(tok));
    });
  }, [allItems, query]);

  useEffect(() => {
    setActiveIndex(0);
  }, [query]);

  useEffect(() => {
    const el = listRef.current?.querySelector<HTMLElement>(`[data-palette-idx="${activeIndex}"]`);
    el?.scrollIntoView({ block: "nearest" });
  }, [activeIndex]);

  const groupLabels: Record<PaletteItem["group"], string> = {
    actions: zh ? "快捷操作" : "Quick Actions",
    pages: zh ? "页面跳转" : "Navigation",
    profiles: zh ? "账号档案" : "Profiles",
    hosts: zh ? "SSH 主机" : "SSH Hosts",
    keys: zh ? "SSH 密钥" : "SSH Keys",
  };

  const grouped = useMemo(() => {
    const order: PaletteItem["group"][] = ["actions", "pages", "profiles", "hosts", "keys"];
    const out: Array<{ group: PaletteItem["group"]; items: Array<{ item: PaletteItem; flatIdx: number }> }> = [];
    let flatIdx = 0;
    for (const g of order) {
      const match = filtered.filter((it) => it.group === g);
      if (match.length === 0) continue;
      out.push({
        group: g,
        items: match.map((item) => ({ item, flatIdx: flatIdx++ })),
      });
    }
    return out;
  }, [filtered]);

  const flatOrdered = useMemo(
    () => grouped.flatMap((g) => g.items.map((x) => x.item)),
    [grouped],
  );

  if (!open) return null;

  return (
    <Modal
      open={open}
      onClose={onClose}
      title={zh ? "快速命令面板" : "Command Palette"}
      subtitle={zh ? "搜索页面、账号、SSH 主机、密钥公钥或快捷操作" : "Jump to pages, profiles, SSH hosts, keys, or actions"}
      widthClass="max-w-lg"
    >
      <div className="space-y-3">
        <div className="relative">
          <Search className="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 h-4 w-4 text-muted-foreground" />
          <input
            autoFocus
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "ArrowDown") {
                e.preventDefault();
                if (flatOrdered.length > 0) {
                  setActiveIndex((i) => (i + 1) % flatOrdered.length);
                }
              } else if (e.key === "ArrowUp") {
                e.preventDefault();
                if (flatOrdered.length > 0) {
                  setActiveIndex((i) => (i - 1 + flatOrdered.length) % flatOrdered.length);
                }
              } else if (e.key === "Enter") {
                e.preventDefault();
                flatOrdered[activeIndex]?.onRun();
              }
            }}
            placeholder={
              zh
                ? "输入命令、账号名、主机别名或密钥文件名..."
                : "Type a command, profile, SSH host, or key..."
            }
            className="flex h-9 w-full rounded-[8px] border border-input bg-card pl-9 pr-3 text-[13px] text-foreground placeholder:text-muted-foreground/60 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          />
        </div>

        <div
          ref={listRef}
          className="max-h-[340px] overflow-y-auto -mx-1 px-1 space-y-3"
        >
          {flatOrdered.length === 0 ? (
            <div className="py-10 text-center text-[12.5px] text-muted-foreground">
              {zh ? "没有匹配的命令或项目" : "No matching commands or items"}
            </div>
          ) : (
            grouped.map((sec) => (
              <div key={sec.group} className="space-y-0.5">
                <div className="px-2 py-1 text-[10.5px] font-semibold uppercase tracking-[0.05em] text-muted-foreground/75">
                  {groupLabels[sec.group]}
                </div>
                {sec.items.map(({ item, flatIdx }) => {
                  const Icon = item.icon;
                  const active = flatIdx === activeIndex;
                  return (
                    <button
                      key={item.id}
                      type="button"
                      data-palette-idx={flatIdx}
                      onMouseEnter={() => setActiveIndex(flatIdx)}
                      onClick={item.onRun}
                      className={cn(
                        "flex w-full items-center justify-between gap-2.5 rounded-[7px] px-2.5 py-2 text-left text-[12.5px] transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                        active
                          ? "bg-accent text-foreground"
                          : "text-foreground/85 hover:bg-accent/60",
                      )}
                    >
                      <div className="flex min-w-0 flex-1 items-center gap-2.5">
                        {item.color ? (
                          <span
                            className="h-2.5 w-2.5 shrink-0 rounded-full"
                            style={{ backgroundColor: item.color }}
                          />
                        ) : (
                          <Icon className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                        )}
                        <div className="min-w-0 flex-1">
                          <div className="truncate font-medium">{item.title}</div>
                          {item.subtitle && (
                            <div className="truncate font-mono text-[11px] text-muted-foreground">
                              {item.subtitle}
                            </div>
                          )}
                        </div>
                      </div>
                      {item.shortcut && (
                        <kbd className="shrink-0 rounded border border-border bg-muted px-1.5 py-0.5 font-mono text-[10px] text-muted-foreground">
                          {item.shortcut}
                        </kbd>
                      )}
                    </button>
                  );
                })}
              </div>
            ))
          )}
        </div>

        <div className="flex items-center justify-between border-t border-border pt-2.5 text-[11px] text-muted-foreground">
          <span>
            {zh ? "↑↓ 选择 · Enter 执行 · Esc 关闭" : "↑↓ Navigate · Enter Run · Esc Close"}
          </span>
          <span className="font-mono">{modKey}K</span>
        </div>
      </div>
    </Modal>
  );
}
