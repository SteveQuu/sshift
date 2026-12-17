import { useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  ArrowLeft,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Copy,
  Download,
  KeyRound,
  Loader2,
  Pencil,
  Plus,
  Search,
  Server,
  Terminal,
  Trash2,
  Wifi,
  X,
} from "lucide-react";
import { InlineSshHostTerminal } from "@/components/SshTestTerminal";
import {
  Badge,
  Button,
  Card,
  Drawer,
  InfoTip,
  Input,
  Modal,
  Select,
  Switch,
} from "@/components/ui";
import { api } from "@/lib/ipc";
import {
  buildSshDirectLoginCmd,
  cn,
  copyToClipboard,
  isGitPreferredKey,
  parseBackendError,
  uid,
} from "@/lib/utils";
import { useAppStore, useI18n } from "@/stores/appStore";
import type { DiscoveredSshHost, SshHost } from "@/types/models";

interface HostFormState {
  id: string;
  name: string;
  alias: string;
  hostname: string;
  port: string;
  user: string;
  keyId: string;
  keyPath: string;
  identitiesOnly: boolean;
  useKeychain: boolean;
  addKeysToAgent: boolean;
  serverAliveInterval: string;
  proxyJump: string;
  proxyCommand: string;
  notes: string;
  enabled: boolean;
}

function slugifyHostAlias(raw: string): string {
  return raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9._-]+/g, "-")
    .replace(/-+/g, "-")
    .replace(/^-+|-+$/g, "");
}

function makeBlankHostForm(prefill?: {
  keyId: string;
  keyPath: string;
  suggestedName?: string;
}): HostFormState {
  const suggested = prefill?.suggestedName?.trim() ?? "";
  return {
    id: uid("host"),
    name: suggested,
    alias: suggested ? slugifyHostAlias(suggested) : "",
    hostname: "",
    port: "22",
    user: "root",
    keyId: prefill?.keyId ?? "",
    keyPath: prefill?.keyPath ?? "",
    identitiesOnly: true,
    useKeychain: false,
    addKeysToAgent: false,
    serverAliveInterval: "60",
    proxyJump: "",
    proxyCommand: "",
    notes: "",
    enabled: true,
  };
}

function hostToForm(host: SshHost): HostFormState {
  return {
    id: host.id,
    name: host.name,
    alias: host.alias,
    hostname: host.hostname,
    port: String(host.port || 22),
    user: host.user || "root",
    keyId: host.keyId,
    keyPath: host.keyPath,
    identitiesOnly: host.identitiesOnly,
    useKeychain: host.useKeychain,
    addKeysToAgent: host.addKeysToAgent,
    serverAliveInterval: host.serverAliveInterval ? String(host.serverAliveInterval) : "",
    proxyJump: host.proxyJump ?? "",
    proxyCommand: host.proxyCommand ?? "",
    notes: host.notes ?? "",
    enabled: host.enabled,
  };
}

function isSafeAliasFormat(alias: string): boolean {
  const t = alias.trim();
  if (!t || t.startsWith("-")) return false;
  return /^[A-Za-z0-9._-]+$/.test(t);
}

function isHostCommittedAndSynced(host: SshHost, committedHosts: SshHost[]): boolean {
  const found = committedHosts.find((h) => h.id === host.id);
  if (!found || !found.enabled) return false;
  return (
    found.alias.trim() === host.alias.trim() &&
    found.hostname.trim() === host.hostname.trim() &&
    found.port === host.port &&
    found.user.trim() === host.user.trim() &&
    found.keyPath.trim() === host.keyPath.trim() &&
    found.identitiesOnly === host.identitiesOnly &&
    found.useKeychain === host.useKeychain &&
    found.addKeysToAgent === host.addKeysToAgent &&
    (found.serverAliveInterval ?? null) === (host.serverAliveInterval ?? null) &&
    (found.proxyJump ?? null) === (host.proxyJump ?? null) &&
    (found.proxyCommand ?? null) === (host.proxyCommand ?? null)
  );
}

export function SshHostsDrawer({
  onOpenNewHostKey,
}: {
  onOpenNewHostKey: (onCreated: (keyId: string, displayPath: string) => void) => void;
}) {
  const { zh } = useI18n();
  const open = useAppStore((s) => s.showSshHostsDrawer);
  const closeDrawer = useAppStore((s) => s.closeSshHostsDrawer);
  const consumePendingAction = useAppStore((s) => s.consumePendingSshHostAction);
  const committed = useAppStore((s) => s.committedConfig);
  const draft = useAppStore((s) => s.draftConfig);
  const keys = useAppStore((s) => s.keys);
  const health = useAppStore((s) => s.health);
  const externalHosts = useAppStore((s) => s.externalHosts);
  const lastTests = useAppStore((s) => s.lastTests);
  const testingHosts = useAppStore((s) => s.testingHosts);
  const applying = useAppStore((s) => s.applying);
  const settings = useAppStore((s) => s.settings);
  const installedTerminals = useAppStore((s) => s.installedTerminals);
  const loadInstalledTerminals = useAppStore((s) => s.loadInstalledTerminals);
  const saveSettings = useAppStore((s) => s.saveSettings);
  const commitOrStage = useAppStore((s) => s.commitOrStage);
  const testSshHost = useAppStore((s) => s.testSshHost);
  const navigateToKey = useAppStore((s) => s.navigateToKey);
  const addToast = useAppStore((s) => s.addToast);

  const isMac = health?.os === "macos";
  const isReadOnly = committed.protectionMode === "read_only";
  const actionBlocked = isReadOnly || applying;
  const readOnlyTip = zh
    ? "当前处于只读模式，请先前往设置切换防串号模式"
    : "Read-only mode active; switch guard mode in Settings";

  const [mode, setMode] = useState<"list" | "form">("list");
  const [editingHostId, setEditingHostId] = useState<string | null>(null);
  const [form, setForm] = useState<HostFormState>(() => makeBlankHostForm());
  const [aliasTouched, setAliasTouched] = useState(false);
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [manualKeyMode, setManualKeyMode] = useState(false);
  const [showAllKeys, setShowAllKeys] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [highlightHostId, setHighlightHostId] = useState<string | null>(null);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const copiedTimerRef = useRef<number | null>(null);
  const [connectingId, setConnectingId] = useState<string | null>(null);
  const [terminalHostId, setTerminalHostId] = useState<string | null>(null);
  const [terminalVerbose, setTerminalVerbose] = useState(false);
  const [deleteTarget, setDeleteTarget] = useState<SshHost | null>(null);
  const [saving, setSaving] = useState(false);

  const highlightTimerRef = useRef<number | null>(null);

  const hosts = draft.sshHosts ?? [];
  const committedHosts = committed.sshHosts ?? [];

  useEffect(() => {
    if (!open) {
      setMode("list");
      setEditingHostId(null);
      setDeleteTarget(null);
      setShowAllKeys(false);
      setManualKeyMode(false);
      setShowAdvanced(false);
      return;
    }
    void loadInstalledTerminals();
    const pending = consumePendingAction();
    if (pending.createWithKey) {
      setEditingHostId(null);
      setForm(makeBlankHostForm(pending.createWithKey));
      setAliasTouched(false);
      setManualKeyMode(false);
      setShowAllKeys(false);
      setShowAdvanced(false);
      setMode("form");
    } else if (pending.focusHostId) {
      setMode("list");
      setSearchQuery("");
      setHighlightHostId(pending.focusHostId);
      const targetId = pending.focusHostId;
      window.requestAnimationFrame(() => {
        document
          .querySelector<HTMLElement>(`[data-ssh-host-id="${CSS.escape(targetId)}"]`)
          ?.scrollIntoView({ behavior: "smooth", block: "center" });
      });
      if (highlightTimerRef.current) window.clearTimeout(highlightTimerRef.current);
      highlightTimerRef.current = window.setTimeout(() => {
        setHighlightHostId((curr) => (curr === targetId ? null : curr));
      }, 2400);
    }
    return () => {
      if (highlightTimerRef.current) {
        window.clearTimeout(highlightTimerRef.current);
        highlightTimerRef.current = null;
      }
      if (copiedTimerRef.current) {
        window.clearTimeout(copiedTimerRef.current);
        copiedTimerRef.current = null;
      }
    };
  }, [open, consumePendingAction]);

  // Discover importable unmanaged non-Git SSH hosts outside the SSHift managed block
  const importableExternalHosts = useMemo(() => {
    const existingAliases = new Set(hosts.map((h) => h.alias.trim().toLowerCase()));
    return externalHosts.filter((eh) => {
      if (eh.inManagedBlock || eh.category !== "non_git_host") return false;
      const primary = eh.patterns.find((p) => isSafeAliasFormat(p));
      if (!primary) return false;
      if (existingAliases.has(primary.toLowerCase())) return false;
      return true;
    });
  }, [externalHosts, hosts]);

  const filteredHosts = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!q) return hosts;
    return hosts.filter((h) =>
      [h.name, h.alias, h.hostname, h.user, h.keyId, h.keyPath, h.notes ?? ""]
        .join(" ")
        .toLowerCase()
        .includes(q),
    );
  }, [hosts, searchQuery]);

  // Conflict check for form alias against Git profile endpoints, other managed SSH hosts, and external blocks
  const aliasConflict = useMemo(() => {
    const a = form.alias.trim();
    if (!a) return null;
    if (!isSafeAliasFormat(a)) {
      return {
        severity: "error" as const,
        message: zh
          ? "别名只能包含英文字母、数字、点、下划线和短横线，且不能以 - 开头"
          : "Alias may only contain ASCII letters, digits, '.', '_', '-', and cannot start with '-'",
      };
    }
    const low = a.toLowerCase();
    for (const p of draft.profiles) {
      if (!p.enabled) continue;
      for (const ep of p.endpoints) {
        const claimed = [...(ep.isDefaultHost ? [ep.hostname] : []), ...ep.aliases].map((s) =>
          s.trim().toLowerCase(),
        );
        if (claimed.includes(low)) {
          return {
            severity: "error" as const,
            message: zh
              ? `与 Git 账号「${p.name}」的 SSH Host 冲突，请换一个别名`
              : `Collides with Git profile "${p.name}"; choose a distinct alias`,
          };
        }
      }
    }
    for (const h of hosts) {
      if (h.id === form.id || !h.enabled) continue;
      if (h.alias.trim().toLowerCase() === low) {
        return {
          severity: "error" as const,
          message: zh
            ? `与已有 SSH 主机「${h.name || h.alias}」别名重复`
            : `Duplicate alias with SSH host "${h.name || h.alias}"`,
        };
      }
    }
    const extClash = externalHosts.some(
      (eh) =>
        !eh.inManagedBlock &&
        eh.patterns.some((p) => p !== "*" && !p.startsWith("!") && p.toLowerCase() === low),
    );
    if (extClash) {
      return {
        severity: "warning" as const,
        message: zh
          ? "与 ~/.ssh/config 托管块外已有的手工 Host 同名（OpenSSH 优先命中靠前的定义）"
          : "Matches an unmanaged Host outside the SSHift block (first match wins in OpenSSH)",
      };
    }
    return null;
  }, [form.alias, form.id, draft.profiles, hosts, externalHosts, zh]);

  const matchedKey = useMemo(
    () =>
      keys.find(
        (k) =>
          (form.keyId && k.id === form.keyId) ||
          (form.keyPath && (k.displayPath === form.keyPath || k.path === form.keyPath)),
      ) ?? null,
    [keys, form.keyId, form.keyPath],
  );

  const { visibleKeys, hiddenGitCount } = useMemo(() => {
    let hidden = 0;
    const list = keys.filter((k) => {
      const isSelected = matchedKey?.id === k.id;
      if (showAllKeys || isSelected) return true;
      if (isGitPreferredKey(k)) {
        hidden++;
        return false;
      }
      return true;
    });
    return { visibleKeys: list, hiddenGitCount: hidden };
  }, [keys, matchedKey, showAllKeys]);

  const openCreateForm = () => {
    setEditingHostId(null);
    setForm(makeBlankHostForm());
    setAliasTouched(false);
    setManualKeyMode(false);
    setShowAllKeys(false);
    setShowAdvanced(false);
    setMode("form");
  };

  const openEditForm = (host: SshHost) => {
    setEditingHostId(host.id);
    setForm(hostToForm(host));
    setAliasTouched(true);
    const hasMatch = keys.some(
      (k) =>
        (host.keyId && k.id === host.keyId) ||
        (host.keyPath && (k.displayPath === host.keyPath || k.path === host.keyPath)),
    );
    setManualKeyMode(Boolean(host.keyPath.trim()) && !hasMatch);
    setShowAllKeys(false);
    setShowAdvanced(
      Boolean(
        host.proxyJump ||
          host.proxyCommand ||
          host.useKeychain ||
          host.addKeysToAgent ||
          host.notes,
      ),
    );
    setMode("form");
  };

  const formValidation = useMemo(() => {
    const alias = form.alias.trim();
    const hn = form.hostname.trim();
    const user = form.user.trim();
    const portStr = form.port.trim();
    const portNum = portStr === "" ? 22 : Number(portStr);

    let hostnameError: string | null = null;
    if (hn && (/\s/.test(hn) || hn.startsWith("-"))) {
      hostnameError = zh
        ? "服务器地址不能包含空格或以 - 开头"
        : "HostName cannot contain spaces or start with '-'";
    }

    let userError: string | null = null;
    if (user && (/\s/.test(user) || user.startsWith("-"))) {
      userError = zh
        ? "登录用户不能包含空格或以 - 开头"
        : "User cannot contain spaces or start with '-'";
    }

    let portError: string | null = null;
    if (!Number.isInteger(portNum) || portNum < 1 || portNum > 65535) {
      portError = zh ? "端口需为 1–65535 的整数" : "Port must be an integer between 1 and 65535";
    }

    let keyPathError: string | null = null;
    if (form.keyPath.includes('"')) {
      keyPathError = zh
        ? '密钥路径不能包含双引号 (")'
        : 'Key path cannot contain double quotes (")';
    }

    let reason: string | null = null;
    if (!alias) {
      reason = zh
        ? "请填写 Host 别名（仅英文字母、数字、._-）"
        : "Enter an ASCII Host alias (letters, digits, . _ -)";
    } else if (!isSafeAliasFormat(alias) || aliasConflict?.severity === "error") {
      reason = aliasConflict?.message ?? (zh ? "Host 别名格式无效" : "Invalid Host alias");
    } else if (!hn) {
      reason = zh ? "请填写服务器地址（IP 或域名）" : "Enter HostName (IP or domain)";
    } else if (hostnameError) {
      reason = hostnameError;
    } else if (userError) {
      reason = userError;
    } else if (portError) {
      reason = portError;
    } else if (keyPathError) {
      reason = keyPathError;
    }

    return {
      valid: reason === null,
      reason,
      hostnameError,
      userError,
      portError,
      keyPathError,
    };
  }, [form, aliasConflict, zh]);
  const formValid = formValidation.valid;

  const handleSaveHost = async () => {
    if (!formValid || actionBlocked || saving) return;
    setSaving(true);
    try {
      const portNum = Math.min(65535, Math.max(1, Number(form.port || "22") || 22));
      const aliveNum = form.serverAliveInterval.trim()
        ? Math.max(0, Number(form.serverAliveInterval.trim()) || 0)
        : 0;
      const cleanAlias = form.alias.trim();
      const nextHost: SshHost = {
        id: editingHostId ?? form.id,
        name: form.name.trim() || cleanAlias,
        alias: cleanAlias,
        hostname: form.hostname.trim(),
        port: portNum,
        user: form.user.trim() || "root",
        keyId: manualKeyMode ? "" : form.keyId.trim(),
        keyPath: form.keyPath.trim(),
        identitiesOnly: form.identitiesOnly,
        useKeychain: form.useKeychain,
        addKeysToAgent: form.addKeysToAgent,
        serverAliveInterval: aliveNum > 0 ? aliveNum : null,
        proxyJump: form.proxyJump.trim() || null,
        proxyCommand: form.proxyCommand.trim() || null,
        notes: form.notes.trim() || null,
        enabled: form.enabled,
      };

      const nextConfig = structuredClone(draft);
      nextConfig.sshHosts = nextConfig.sshHosts ?? [];
      nextConfig.keyPurposes = nextConfig.keyPurposes ?? {};
      if (editingHostId) {
        nextConfig.sshHosts = nextConfig.sshHosts.map((h) =>
          h.id === editingHostId ? nextHost : h,
        );
      } else {
        nextConfig.sshHosts.push(nextHost);
      }
      // If a previously untagged key is bound to an SSH host, remember its ssh_host purpose
      if (nextHost.keyId && !nextConfig.keyPurposes[nextHost.keyId]) {
        const boundToGit = nextConfig.profiles.some((p) =>
          p.endpoints.some((e) => e.keyId === nextHost.keyId),
        );
        if (!boundToGit) {
          nextConfig.keyPurposes[nextHost.keyId] = "ssh_host";
        }
      }

      const ok = await commitOrStage({
        nextConfig,
        reason: editingHostId
          ? zh
            ? `更新 SSH 主机 ${nextHost.alias}`
            : `Update SSH host ${nextHost.alias}`
          : zh
            ? `添加 SSH 主机 ${nextHost.alias}`
            : `Add SSH host ${nextHost.alias}`,
      });
      if (ok) {
        setMode("list");
        setEditingHostId(null);
      }
    } finally {
      setSaving(false);
    }
  };

  const handleToggleHost = async (host: SshHost, enabled: boolean) => {
    if (actionBlocked) return;
    const nextConfig = structuredClone(draft);
    nextConfig.sshHosts = (nextConfig.sshHosts ?? []).map((h) =>
      h.id === host.id ? { ...h, enabled } : h,
    );
    await commitOrStage({
      nextConfig,
      reason: enabled
        ? zh
          ? `启用 SSH 主机 ${host.alias}`
          : `Enable SSH host ${host.alias}`
        : zh
          ? `停用 SSH 主机 ${host.alias}`
          : `Disable SSH host ${host.alias}`,
    });
  };

  const handleConfirmDelete = async () => {
    if (!deleteTarget || actionBlocked) return;
    const target = deleteTarget;
    setDeleteTarget(null);
    const nextConfig = structuredClone(draft);
    nextConfig.sshHosts = (nextConfig.sshHosts ?? []).filter((h) => h.id !== target.id);
    await commitOrStage({
      nextConfig,
      reason: zh ? `删除 SSH 主机 ${target.alias}` : `Delete SSH host ${target.alias}`,
      forceDiff: true,
    });
  };

  const handleImportExternalHost = async (eh: DiscoveredSshHost) => {
    if (actionBlocked) return;
    const primaryAlias = eh.patterns.find((p) => isSafeAliasFormat(p)) ?? "";
    if (!primaryAlias) return;
    const keyPath = eh.identityFiles[0] ?? "";
    const matched = keys.find(
      (k) => keyPath && (k.displayPath === keyPath || k.path === keyPath || k.filename === keyPath.split(/[\\/]/).pop()),
    );
    const imported: SshHost = {
      id: uid("host"),
      name: primaryAlias,
      alias: primaryAlias,
      hostname: (eh.hostname ?? primaryAlias).trim(),
      port: eh.port || 22,
      user: (eh.user ?? "root").trim() || "root",
      keyId: matched?.id ?? "",
      keyPath: matched?.displayPath ?? keyPath,
      identitiesOnly: eh.identitiesOnly || Boolean(keyPath),
      useKeychain: eh.useKeychain,
      addKeysToAgent: eh.addKeysToAgent,
      serverAliveInterval: eh.serverAliveInterval ?? null,
      proxyJump: eh.proxyJump ?? null,
      proxyCommand: eh.proxyCommand ?? null,
      notes: null,
      enabled: true,
    };
    const nextConfig = structuredClone(draft);
    nextConfig.sshHosts = [...(nextConfig.sshHosts ?? []), imported];
    await commitOrStage({
      nextConfig,
      reason: zh
        ? `导入外部 SSH 主机 ${primaryAlias} 至 SSHift 托管`
        : `Import external SSH host ${primaryAlias} into SSHift`,
      forceDiff: true,
      strip: {
        sshConfigRanges: [eh.lineRange],
        gitconfigRanges: [],
        stripExternalGlobalUser: false,
      },
    });
  };

  const handleConnectTerminal = async (host: SshHost) => {
    setConnectingId(host.id);
    try {
      await api.openSshHostTerminal(host.id);
      addToast(
        "info",
        zh ? `已在终端打开 ssh ${host.alias}` : `Opened terminal for ssh ${host.alias}`,
      );
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    } finally {
      setConnectingId(null);
    }
  };

  const copyHostCommand = async (badgeKey: string, cmd: string) => {
    const ok = await copyToClipboard(cmd);
    if (ok) {
      setCopiedKey(badgeKey);
      addToast("success", zh ? `已复制：${cmd}` : `Copied: ${cmd}`);
      if (copiedTimerRef.current) window.clearTimeout(copiedTimerRef.current);
      copiedTimerRef.current = window.setTimeout(() => {
        setCopiedKey((curr) => (curr === badgeKey ? null : curr));
      }, 1500);
    } else {
      addToast("error", zh ? "复制失败，请手动复制" : "Copy failed");
    }
  };

  const handleCopyCmd = async (host: SshHost) => {
    await copyHostCommand(`${host.id}:alias`, `ssh ${host.alias}`);
  };

  const handleCopyDirectCmd = async (host: SshHost, keyDisplayPath?: string | null) => {
    const cmd = buildSshDirectLoginCmd({
      keyPath: keyDisplayPath || host.keyPath,
      user: host.user,
      hostname: host.hostname,
      port: host.port,
      proxyJump: host.proxyJump,
    });
    await copyHostCommand(`${host.id}:direct`, cmd);
  };

  const handleKeyJump = (keyId: string) => {
    closeDrawer();
    navigateToKey(keyId);
  };

  const drawerTitle =
    mode === "form"
      ? editingHostId
        ? zh
          ? "编辑 SSH 主机"
          : "Edit SSH Host"
        : zh
          ? "新增 SSH 主机"
          : "Add SSH Host"
      : zh
        ? "SSH 主机"
        : "SSH Hosts";

  const drawerSubtitle =
    mode === "form"
      ? zh
        ? "仅写入 ~/.ssh/config 托管块，不写入 Git 配置或路由规则"
        : "Written only to the ~/.ssh/config managed block; never affects Git routing"
      : zh
        ? "管理 VPS / Linux 服务器 SSH 连接，支持终端一键直连与托盘快捷入口"
        : "Manage VPS / Linux server hosts in ~/.ssh/config with 1-click Terminal & tray quick-connect";

  const handleTestHost = (host: SshHost, verbose = false) => {
    setTerminalHostId(host.id);
    setTerminalVerbose(verbose);
    void testSshHost(host.id, { verbose, silentToast: true });
  };

  const activeTerminalHost =
    mode === "list" && terminalHostId
      ? hosts.find((h) => h.id === terminalHostId) ?? null
      : null;
  const activeTerminalKeyMeta = activeTerminalHost
    ? keys.find(
        (k) =>
          (activeTerminalHost.keyId && k.id === activeTerminalHost.keyId) ||
          (activeTerminalHost.keyPath &&
            (k.displayPath === activeTerminalHost.keyPath ||
              k.path === activeTerminalHost.keyPath)),
      ) ?? null
    : null;

  return (
    <>
      <Drawer
        open={open}
        onClose={saving ? undefined : closeDrawer}
        title={drawerTitle}
        subtitle={drawerSubtitle}
        widthClass="max-w-[640px]"
        bottomSlot={
          activeTerminalHost ? (
            <InlineSshHostTerminal
              hostName={activeTerminalHost.name || activeTerminalHost.alias}
              alias={activeTerminalHost.alias}
              keyPath={
                activeTerminalKeyMeta?.displayPath ||
                activeTerminalHost.keyPath ||
                activeTerminalHost.keyId ||
                ""
              }
              keyAlgorithm={
                activeTerminalKeyMeta ? activeTerminalKeyMeta.algorithm.toUpperCase() : null
              }
              running={Boolean(testingHosts[activeTerminalHost.id])}
              verbose={terminalVerbose}
              result={lastTests[`ssh_host:${activeTerminalHost.id}`] ?? null}
              onRetry={() => handleTestHost(activeTerminalHost, false)}
              onVerboseDebug={() => handleTestHost(activeTerminalHost, true)}
              onClose={() => setTerminalHostId(null)}
            />
          ) : undefined
        }
        footer={
          mode === "form" ? (
            <>
              <Button
                variant="outline"
                size="sm"
                disabled={saving}
                onClick={() => {
                  setMode("list");
                  setEditingHostId(null);
                }}
              >
                <ArrowLeft className="h-3.5 w-3.5" />
                {zh ? "返回列表" : "Back"}
              </Button>
              <div className="flex items-center gap-2.5 min-w-0">
                {!formValid && !isReadOnly && formValidation.reason && (
                  <span
                    className="truncate text-[11px] text-amber-700 dark:text-amber-400 max-w-[260px]"
                    title={formValidation.reason}
                  >
                    {formValidation.reason}
                  </span>
                )}
                <Button
                  size="sm"
                  disabled={!formValid || actionBlocked || saving}
                  title={isReadOnly ? readOnlyTip : formValidation.reason ?? undefined}
                  onClick={() => void handleSaveHost()}
                >
                  {saving && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                  {settings.writeMode === "draft"
                    ? zh
                      ? "暂存到草稿"
                      : "Stage to Draft"
                    : zh
                      ? "保存并写入 ~/.ssh/config"
                      : "Save & Apply"}
                </Button>
              </div>
            </>
          ) : (
            <>
              <div className="flex flex-wrap items-center gap-2 min-w-0">
                <label className="inline-flex items-center gap-1.5 text-[11px] text-muted-foreground">
                  <Terminal className="h-3.5 w-3.5 shrink-0" />
                  <span className="shrink-0">{zh ? "终端" : "Terminal"}</span>
                  <Select
                    className="h-[26px] w-[156px] text-[11.5px] py-0"
                    value={settings.preferredTerminal ?? ""}
                    onChange={(e) => {
                      const nextTerm = e.target.value || null;
                      void saveSettings({ preferredTerminal: nextTerm }, { silentToast: true });
                    }}
                  >
                    <option value="">{zh ? "系统默认" : "System Default"}</option>
                    {installedTerminals.map((term) => (
                      <option key={term.id} value={term.id}>
                        {term.name}
                      </option>
                    ))}
                    {settings.preferredTerminal &&
                      !installedTerminals.some((t) => t.id === settings.preferredTerminal) && (
                        <option value={settings.preferredTerminal}>
                          {settings.preferredTerminal}
                        </option>
                      )}
                  </Select>
                </label>
                <span className="text-[11px] text-muted-foreground/80">
                  {zh ? `共 ${hosts.length} 台` : `${hosts.length} host(s)`}
                </span>
              </div>
              <Button
                size="sm"
                disabled={actionBlocked}
                title={isReadOnly ? readOnlyTip : undefined}
                onClick={openCreateForm}
              >
                <Plus className="h-3.5 w-3.5" />
                {zh ? "新增主机" : "Add Host"}
              </Button>
            </>
          )
        }
      >
        {mode === "list" ? (
          <div className="space-y-4">
            {/* Search bar when list grows */}
            {(hosts.length >= 4 || searchQuery.trim()) && (
              <div className="relative">
                <Search className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 h-3.5 w-3.5 text-muted-foreground" />
                <Input
                  className="pl-8 pr-7 text-[12px]"
                  value={searchQuery}
                  onChange={(e) => setSearchQuery(e.target.value)}
                  placeholder={
                    zh
                      ? "搜索主机名、别名、IP、用户或密钥..."
                      : "Search name, alias, host, user, or key..."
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
            )}

            {/* Import banner for external unmanaged non-Git hosts */}
            {importableExternalHosts.length > 0 && (
              <div className="rounded-[10px] border border-border bg-muted/45 p-3 space-y-2">
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-1.5 text-[12px] font-medium text-foreground/90">
                    <Download className="h-3.5 w-3.5 text-muted-foreground" />
                    <span>
                      {zh
                        ? `检测到 ${importableExternalHosts.length} 台 ~/.ssh/config 块外的手工服务器`
                        : `Found ${importableExternalHosts.length} unmanaged server host(s) in ~/.ssh/config`}
                    </span>
                  </div>
                </div>
                <div className="space-y-1.5">
                  {importableExternalHosts.map((eh) => {
                    const primary =
                      eh.patterns.find((p) => isSafeAliasFormat(p)) ?? eh.patterns[0];
                    return (
                      <div
                        key={eh.id}
                        className="flex items-center justify-between gap-2 rounded-[7px] border border-border/80 bg-card px-2.5 py-1.5"
                      >
                        <div className="min-w-0">
                          <span className="font-mono text-[12px] font-medium text-foreground">
                            {primary}
                          </span>
                          <span className="ml-2 font-mono text-[11px] text-muted-foreground">
                            {(eh.user ?? "root") +
                              "@" +
                              (eh.hostname ?? primary) +
                              (eh.port !== 22 ? `:${eh.port}` : "")}
                          </span>
                        </div>
                        <Button
                          variant="outline"
                          size="xs"
                          disabled={actionBlocked}
                          title={isReadOnly ? readOnlyTip : undefined}
                          onClick={() => void handleImportExternalHost(eh)}
                        >
                          {zh ? "迁入托管" : "Import"}
                        </Button>
                      </div>
                    );
                  })}
                </div>
              </div>
            )}

            {/* Host list or empty state */}
            {hosts.length === 0 ? (
              <Card className="empty-grid px-6 py-12 text-center">
                <div className="mx-auto mb-3 flex h-10 w-10 items-center justify-center rounded-[10px] border border-border bg-card surface-control">
                  <Server className="h-5 w-5 text-muted-foreground" />
                </div>
                <p className="text-[14px] font-semibold text-foreground">
                  {zh ? "还没有托管的 SSH 主机" : "No managed SSH hosts yet"}
                </p>
                <p className="mx-auto mt-1 max-w-sm text-[12px] text-muted-foreground leading-relaxed">
                  {zh
                    ? "把常用的 VPS / Linux 服务器（如 DMIT、测试机、跳板机）加进来，写入原生 ~/.ssh/config 后即可从这里或右上角托盘一键拉起终端连接。"
                    : "Add your VPS or Linux servers here to manage ~/.ssh/config aliases, bind dedicated keys, and connect in 1 click from here or the tray menu."}
                </p>
                <Button
                  size="sm"
                  className="mt-4"
                  disabled={actionBlocked}
                  title={isReadOnly ? readOnlyTip : undefined}
                  onClick={openCreateForm}
                >
                  <Plus className="h-3.5 w-3.5" />
                  {zh ? "新增第一台主机" : "Add First SSH Host"}
                </Button>
              </Card>
            ) : filteredHosts.length === 0 ? (
              <Card className="px-5 py-10 text-center text-[12.5px] text-muted-foreground">
                {zh ? "没有匹配的 SSH 主机" : "No matching SSH hosts"}
              </Card>
            ) : (
              <div className="space-y-2.5">
                {filteredHosts.map((host) => {
                  const synced = isHostCommittedAndSynced(host, committedHosts);
                  const testRes = lastTests[`ssh_host:${host.id}`];
                  const isTesting = Boolean(testingHosts[host.id]);
                  const matchedKeyMeta = keys.find(
                    (k) =>
                      (host.keyId && k.id === host.keyId) ||
                      (host.keyPath &&
                        (k.displayPath === host.keyPath || k.path === host.keyPath)),
                  );
                  const targetAddr = `${host.user || "root"}@${host.hostname}${host.port !== 22 ? `:${host.port}` : ""}`;

                  return (
                    <Card
                      key={host.id}
                      data-ssh-host-id={host.id}
                      className={cn(
                        "p-3.5 transition-all",
                        !host.enabled && "opacity-60",
                        highlightHostId === host.id && "card-focus-highlight",
                      )}
                    >
                      <div className="flex items-start justify-between gap-2.5">
                        <div className="min-w-0 flex-1 space-y-1.5">
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="text-[13.5px] font-semibold text-foreground truncate">
                              {host.name || host.alias}
                            </span>
                            <span className="rounded-[5px] border border-border bg-muted px-1.5 py-0.5 font-mono text-[11px] font-medium text-foreground">
                              ssh {host.alias}
                            </span>
                            {!host.enabled && (
                              <Badge variant="outline">{zh ? "已停用" : "Disabled"}</Badge>
                            )}
                            {host.enabled && !synced && (
                              <Badge variant="warning">{zh ? "待应用" : "Pending"}</Badge>
                            )}
                            {testRes && (
                              <button
                                type="button"
                                onClick={() => {
                                  setTerminalHostId(host.id);
                                  setTerminalVerbose(Boolean(testRes.verbose));
                                }}
                                title={
                                  zh
                                    ? "点击在下方终端查看完整测试输出"
                                    : "Click to inspect full test output below"
                                }
                                className="cursor-pointer"
                              >
                                <Badge variant={testRes.success ? "success" : "destructive"}>
                                  {testRes.success ? (
                                    <CheckCircle2 className="h-3 w-3" />
                                  ) : (
                                    <AlertTriangle className="h-3 w-3" />
                                  )}
                                  <span>
                                    {testRes.success
                                      ? `${testRes.latencyMs}ms`
                                      : zh
                                        ? "未连通"
                                        : "Failed"}
                                  </span>
                                </Badge>
                              </button>
                            )}
                          </div>

                          <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1 text-[11.5px] text-muted-foreground">
                            <span className="font-mono text-foreground/80">{targetAddr}</span>
                            {matchedKeyMeta ? (
                              <button
                                type="button"
                                onClick={() => handleKeyJump(matchedKeyMeta.id)}
                                className="inline-flex items-center gap-1 rounded-[5px] border border-border bg-background px-1.5 py-0.5 font-mono text-[11px] text-foreground/85 hover:border-foreground/30 hover:text-foreground transition-colors cursor-pointer"
                                title={zh ? "在 SSH 密钥页查看此密钥" : "Inspect key in SSH Keys"}
                              >
                                <KeyRound className="h-3 w-3 text-muted-foreground" />
                                <span className="truncate max-w-[200px]">
                                  {matchedKeyMeta.filename}
                                </span>
                              </button>
                            ) : host.keyPath ? (
                              <span className="inline-flex items-center gap-1 font-mono text-[11px]">
                                <KeyRound className="h-3 w-3" />
                                {host.keyPath}
                              </span>
                            ) : (
                              <span className="text-[11px] text-muted-foreground/75">
                                {zh ? "使用系统默认密钥 / 密码" : "Default key / password"}
                              </span>
                            )}
                            {host.proxyJump && (
                              <span className="font-mono text-[11px]">
                                Jump: {host.proxyJump}
                              </span>
                            )}
                            {host.serverAliveInterval ? (
                              <span className="text-[11px]">
                                {zh
                                  ? `保活 ${host.serverAliveInterval}s`
                                  : `KeepAlive ${host.serverAliveInterval}s`}
                              </span>
                            ) : null}
                          </div>

                          {host.notes && (
                            <p className="text-[11.5px] text-muted-foreground/85 break-words">
                              {host.notes}
                            </p>
                          )}
                          {testRes && !testRes.success && (
                            <p className="text-[11px] text-red-600 dark:text-red-400 break-words">
                              {testRes.summary}
                            </p>
                          )}
                        </div>

                        <Switch
                          checked={host.enabled}
                          disabled={actionBlocked}
                          title={isReadOnly ? readOnlyTip : undefined}
                          aria-label={zh ? `切换启用 ${host.alias}` : `Toggle ${host.alias}`}
                          onCheckedChange={(v) => void handleToggleHost(host, v)}
                        />
                      </div>

                      <div className="mt-3 flex flex-wrap items-center justify-between gap-2 border-t border-border/70 pt-2.5">
                        <div className="flex flex-wrap items-center gap-1.5">
                          <Button
                            size="xs"
                            disabled={!host.enabled || !synced || connectingId === host.id}
                            title={
                              !host.enabled
                                ? zh
                                  ? "请先启用该主机"
                                  : "Enable host first"
                                : !synced
                                  ? zh
                                    ? "请先应用变更到 ~/.ssh/config 后再连接"
                                    : "Apply pending changes to ~/.ssh/config first"
                                  : `ssh ${host.alias}`
                            }
                            onClick={() => void handleConnectTerminal(host)}
                          >
                            {connectingId === host.id ? (
                              <Loader2 className="h-3 w-3 animate-spin" />
                            ) : (
                              <Terminal className="h-3 w-3" />
                            )}
                            {zh ? "终端连接" : "Connect"}
                          </Button>
                          <Button
                            variant="outline"
                            size="xs"
                            title={
                              zh
                                ? `复制别名命令：ssh ${host.alias}（依赖本机 ~/.ssh/config）`
                                : `Copy alias command: ssh ${host.alias} (uses ~/.ssh/config)`
                            }
                            onClick={() => void handleCopyCmd(host)}
                          >
                            {copiedKey === `${host.id}:alias` ? (
                              <Check className="h-3 w-3 text-emerald-500" />
                            ) : (
                              <Copy className="h-3 w-3" />
                            )}
                            {zh ? "复制命令" : "Copy"}
                          </Button>
                          <Button
                            variant="outline"
                            size="xs"
                            title={buildSshDirectLoginCmd({
                              keyPath: matchedKeyMeta?.displayPath || host.keyPath,
                              user: host.user,
                              hostname: host.hostname,
                              port: host.port,
                              proxyJump: host.proxyJump,
                            })}
                            onClick={() =>
                              void handleCopyDirectCmd(host, matchedKeyMeta?.displayPath)
                            }
                          >
                            {copiedKey === `${host.id}:direct` ? (
                              <Check className="h-3 w-3 text-emerald-500" />
                            ) : (
                              <KeyRound className="h-3 w-3" />
                            )}
                            {matchedKeyMeta?.displayPath || host.keyPath
                              ? zh
                                ? "复制 -i"
                                : "Copy -i"
                              : zh
                                ? "直连命令"
                                : "Direct"}
                          </Button>
                          <Button
                            variant="outline"
                            size="xs"
                            disabled={!host.enabled || !synced || isTesting}
                            title={
                              !synced
                                ? zh
                                  ? "请先应用变更到 ~/.ssh/config 后再测试"
                                  : "Apply pending changes first"
                                : zh
                                  ? "测试非交互公钥连通性（首次连接需先在终端确认服务器指纹）"
                                  : "Test batch key auth (connect in Terminal first to trust new host key)"
                            }
                            onClick={() => handleTestHost(host, false)}
                          >
                            {isTesting ? (
                              <Loader2 className="h-3 w-3 animate-spin" />
                            ) : (
                              <Wifi className="h-3 w-3" />
                            )}
                            {zh ? "测连通" : "Test"}
                          </Button>
                        </div>

                        <div className="flex items-center gap-1">
                          <Button
                            variant="ghost"
                            size="xs"
                            disabled={actionBlocked}
                            title={isReadOnly ? readOnlyTip : zh ? "编辑" : "Edit"}
                            onClick={() => openEditForm(host)}
                          >
                            <Pencil className="h-3 w-3" />
                            {zh ? "编辑" : "Edit"}
                          </Button>
                          <Button
                            variant="ghost"
                            size="icon-sm"
                            disabled={actionBlocked}
                            aria-label={
                              zh
                                ? `删除主机 ${host.name || host.alias}`
                                : `Delete host ${host.name || host.alias}`
                            }
                            title={isReadOnly ? readOnlyTip : zh ? "删除" : "Delete"}
                            className="text-red-600 hover:bg-red-500/10 hover:text-red-600 dark:text-red-400"
                            onClick={() => setDeleteTarget(host)}
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                          </Button>
                        </div>
                      </div>
                    </Card>
                  );
                })}
              </div>
            )}
          </div>
        ) : (
          /* Form view */
          <div className="space-y-4">
            <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2">
              <div>
                <label className="mb-1.5 block text-[12px] font-medium text-foreground/85">
                  {zh ? "显示名称" : "Display Name"}
                </label>
                <Input
                  value={form.name}
                  placeholder={zh ? "如：DMIT 洛杉矶 / 测试机" : "e.g. DMIT LA / Prod Server"}
                  onChange={(e) => {
                    const nextName = e.target.value;
                    setForm((prev) => ({
                      ...prev,
                      name: nextName,
                      alias: aliasTouched ? prev.alias : slugifyHostAlias(nextName),
                    }));
                  }}
                />
              </div>

              <div>
                <div className="mb-1.5 flex items-center justify-between gap-2">
                  <span className="inline-flex items-center gap-1 text-[12px] font-medium text-foreground/85">
                    {zh ? "Host 别名" : "Host Alias"}
                    <InfoTip
                      content={
                        zh
                          ? "写入 ~/.ssh/config 的 Host 名称，配好后在终端直接敲 ssh <别名> 即可连接。"
                          : "The OpenSSH Host alias written to ~/.ssh/config so you can run `ssh <alias>`."
                      }
                    />
                  </span>
                  {form.alias.trim() && (
                    <span className="font-mono text-[10.5px] text-muted-foreground">
                      ssh {form.alias.trim()}
                    </span>
                  )}
                </div>
                <Input
                  className="font-mono"
                  value={form.alias}
                  placeholder="dmit"
                  onChange={(e) => {
                    setAliasTouched(true);
                    setForm((prev) => ({ ...prev, alias: e.target.value }));
                  }}
                />
                {aliasConflict && (
                  <p
                    className={cn(
                      "mt-1 text-[11px]",
                      aliasConflict.severity === "error"
                        ? "text-red-600 dark:text-red-400"
                        : "text-amber-600 dark:text-amber-400",
                    )}
                  >
                    {aliasConflict.message}
                  </p>
                )}
              </div>
            </div>

            <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-12">
              <div className="sm:col-span-6">
                <label className="mb-1.5 block text-[12px] font-medium text-foreground/85">
                  {zh ? "服务器地址（IP 或域名）" : "HostName (IP or Domain)"}
                </label>
                <Input
                  className="font-mono"
                  value={form.hostname}
                  placeholder="203.0.113.10"
                  onChange={(e) => setForm((prev) => ({ ...prev, hostname: e.target.value }))}
                />
                {formValidation.hostnameError && (
                  <p className="mt-1 text-[11px] text-red-600 dark:text-red-400">
                    {formValidation.hostnameError}
                  </p>
                )}
              </div>
              <div className="sm:col-span-3">
                <label className="mb-1.5 block text-[12px] font-medium text-foreground/85">
                  {zh ? "登录用户" : "User"}
                </label>
                <Input
                  className="font-mono"
                  value={form.user}
                  placeholder="root"
                  onChange={(e) => setForm((prev) => ({ ...prev, user: e.target.value }))}
                />
                {formValidation.userError && (
                  <p className="mt-1 text-[11px] text-red-600 dark:text-red-400">
                    {formValidation.userError}
                  </p>
                )}
              </div>
              <div className="sm:col-span-3">
                <label className="mb-1.5 block text-[12px] font-medium text-foreground/85">
                  {zh ? "端口" : "Port"}
                </label>
                <Input
                  className="font-mono"
                  type="number"
                  min={1}
                  max={65535}
                  value={form.port}
                  onChange={(e) => setForm((prev) => ({ ...prev, port: e.target.value }))}
                />
                {formValidation.portError && (
                  <p className="mt-1 text-[11px] text-red-600 dark:text-red-400">
                    {formValidation.portError}
                  </p>
                )}
              </div>
            </div>

            {/* Key picker — isolated by purpose with optional override */}
            <div className="space-y-1.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="inline-flex items-center gap-1 text-[12px] font-medium text-foreground/85">
                  {zh ? "绑定 SSH 私钥" : "SSH Private Key"}
                  <InfoTip
                    content={
                      zh
                        ? "默认只显示「未绑定」和「SSH 主机」用途的密钥，避免把 GitHub / 公司 Git 私钥误绑到 VPS 上。"
                        : "By default shows unbound and SSH-host keys only, preventing accidental reuse of Git keys on VPS hosts."
                    }
                  />
                </span>
                <div className="flex items-center gap-2">
                  {!manualKeyMode && hiddenGitCount > 0 && (
                    <label className="inline-flex items-center gap-1.5 text-[11px] text-muted-foreground cursor-pointer select-none">
                      <input
                        type="checkbox"
                        className="h-3.5 w-3.5 rounded border-border accent-primary cursor-pointer"
                        checked={showAllKeys}
                        onChange={(e) => setShowAllKeys(e.target.checked)}
                      />
                      <span>
                        {zh
                          ? `显示全部密钥 (+${hiddenGitCount})`
                          : `Show all keys (+${hiddenGitCount})`}
                      </span>
                    </label>
                  )}
                  <button
                    type="button"
                    className="text-[11px] text-muted-foreground hover:text-foreground cursor-pointer"
                    onClick={() => setManualKeyMode((v) => !v)}
                  >
                    {manualKeyMode
                      ? zh
                        ? "从列表选择"
                        : "Pick from list"
                      : zh
                        ? "手动填路径"
                        : "Manual path"}
                  </button>
                  <Button
                    variant="outline"
                    size="xs"
                    disabled={isReadOnly}
                    onClick={() =>
                      onOpenNewHostKey((keyId, displayPath) => {
                        setManualKeyMode(false);
                        setForm((prev) => ({ ...prev, keyId, keyPath: displayPath }));
                      })
                    }
                  >
                    <Plus className="h-3 w-3" />
                    {zh ? "新建主机密钥" : "New Host Key"}
                  </Button>
                </div>
              </div>

              {manualKeyMode ? (
                <div>
                  <Input
                    className="font-mono text-[12px]"
                    value={form.keyPath}
                    placeholder="~/.ssh/id_ed25519_dmit"
                    onChange={(e) =>
                      setForm((prev) => ({ ...prev, keyId: "", keyPath: e.target.value }))
                    }
                  />
                  {formValidation.keyPathError && (
                    <p className="mt-1 text-[11px] text-red-600 dark:text-red-400">
                      {formValidation.keyPathError}
                    </p>
                  )}
                </div>
              ) : (
                <Select
                  className="font-mono text-[12px]"
                  value={matchedKey ? matchedKey.id : ""}
                  onChange={(e) => {
                    if (!e.target.value) {
                      setForm((prev) => ({ ...prev, keyId: "", keyPath: "" }));
                      return;
                    }
                    const found = keys.find((k) => k.id === e.target.value);
                    if (found) {
                      setForm((prev) => ({
                        ...prev,
                        keyId: found.id,
                        keyPath: found.displayPath,
                      }));
                    }
                  }}
                >
                  <option value="">
                    {zh
                      ? "不指定私钥（使用 ssh-agent 或密码登录）"
                      : "None (use ssh-agent or password login)"}
                  </option>
                  {visibleKeys.map((k) => {
                    const tags: string[] = [];
                    if (k.hostReferences.length > 0) {
                      tags.push(
                        zh
                          ? `主机: ${k.hostReferences.map((r) => r.alias).join(", ")}`
                          : `Host: ${k.hostReferences.map((r) => r.alias).join(", ")}`,
                      );
                    } else if (k.declaredPurpose === "ssh_host") {
                      tags.push(zh ? "SSH 主机" : "SSH Host");
                    }
                    if (k.referencedBy.length > 0) {
                      tags.push(zh ? "Git 已用" : "Git in use");
                    } else if (k.declaredPurpose === "git") {
                      tags.push("Git");
                    }
                    return (
                      <option key={k.id} value={k.id}>
                        {k.filename}
                        {tags.length > 0 ? ` (${tags.join(" · ")})` : ""}
                      </option>
                    );
                  })}
                </Select>
              )}
            </div>

            {/* Collapsible advanced options */}
            <div className="rounded-[9px] border border-border bg-muted/35">
              <button
                type="button"
                onClick={() => setShowAdvanced((v) => !v)}
                className="flex w-full items-center justify-between px-3.5 py-2.5 text-[12px] font-medium text-foreground/85 hover:text-foreground cursor-pointer"
              >
                <span>{zh ? "高级选项（保活、跳板机、钥匙串、备注）" : "Advanced (KeepAlive, ProxyJump, Keychain, Notes)"}</span>
                {showAdvanced ? (
                  <ChevronDown className="h-3.5 w-3.5 text-muted-foreground" />
                ) : (
                  <ChevronRight className="h-3.5 w-3.5 text-muted-foreground" />
                )}
              </button>

              {showAdvanced && (
                <div className="space-y-3 border-t border-border px-3.5 py-3">
                  <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                    <div>
                      <label className="mb-1 block text-[11.5px] font-medium text-foreground/80">
                        {zh ? "心跳保活间隔（秒）" : "ServerAliveInterval (sec)"}
                      </label>
                      <Input
                        className="font-mono text-[12px]"
                        type="number"
                        min={0}
                        max={3600}
                        placeholder="60"
                        value={form.serverAliveInterval}
                        onChange={(e) =>
                          setForm((prev) => ({ ...prev, serverAliveInterval: e.target.value }))
                        }
                      />
                    </div>
                    <div>
                      <label className="mb-1 block text-[11.5px] font-medium text-foreground/80">
                        {zh ? "跳板机（ProxyJump）" : "ProxyJump"}
                      </label>
                      <Input
                        className="font-mono text-[12px]"
                        placeholder={zh ? "如：bastion" : "e.g. bastion"}
                        value={form.proxyJump}
                        onChange={(e) =>
                          setForm((prev) => ({ ...prev, proxyJump: e.target.value }))
                        }
                      />
                    </div>
                  </div>

                  <div>
                    <label className="mb-1 block text-[11.5px] font-medium text-foreground/80">
                      ProxyCommand
                    </label>
                    <Input
                      className="font-mono text-[12px]"
                      placeholder="nc -X 5 -x 127.0.0.1:7890 %h %p"
                      value={form.proxyCommand}
                      onChange={(e) =>
                        setForm((prev) => ({ ...prev, proxyCommand: e.target.value }))
                      }
                    />
                  </div>

                  <div className="flex flex-wrap items-center gap-x-5 gap-y-2 pt-1">
                    <label className="inline-flex items-center gap-2 text-[12px] cursor-pointer">
                      <Switch
                        checked={form.identitiesOnly}
                        onCheckedChange={(v) =>
                          setForm((prev) => ({ ...prev, identitiesOnly: v }))
                        }
                      />
                      <span>IdentitiesOnly</span>
                    </label>
                    <label className="inline-flex items-center gap-2 text-[12px] cursor-pointer">
                      <Switch
                        checked={form.addKeysToAgent}
                        onCheckedChange={(v) =>
                          setForm((prev) => ({ ...prev, addKeysToAgent: v }))
                        }
                      />
                      <span>AddKeysToAgent</span>
                    </label>
                    {isMac && (
                      <label className="inline-flex items-center gap-2 text-[12px] cursor-pointer">
                        <Switch
                          checked={form.useKeychain}
                          onCheckedChange={(v) =>
                            setForm((prev) => ({ ...prev, useKeychain: v }))
                          }
                        />
                        <span>UseKeychain (macOS)</span>
                      </label>
                    )}
                  </div>

                  <div>
                    <label className="mb-1 block text-[11.5px] font-medium text-foreground/80">
                      {zh ? "备注" : "Notes"}
                    </label>
                    <Input
                      className="text-[12px]"
                      placeholder={zh ? "机房、用途、到期日等备忘..." : "Region, purpose, renewal note..."}
                      value={form.notes}
                      onChange={(e) => setForm((prev) => ({ ...prev, notes: e.target.value }))}
                    />
                  </div>
                </div>
              )}
            </div>
          </div>
        )}
      </Drawer>

      {/* Delete confirmation modal */}
      <Modal
        open={Boolean(deleteTarget)}
        onClose={() => setDeleteTarget(null)}
        title={zh ? "删除 SSH 主机" : "Delete SSH Host"}
        widthClass="max-w-md"
        footer={
          <>
            <Button variant="outline" size="sm" onClick={() => setDeleteTarget(null)}>
              {zh ? "取消" : "Cancel"}
            </Button>
            <Button variant="destructive" size="sm" onClick={() => void handleConfirmDelete()}>
              {zh ? "预览 Diff 并删除" : "Preview Diff & Delete"}
            </Button>
          </>
        }
      >
        <p className="text-[12.5px] text-foreground/90 leading-relaxed">
          {zh
            ? `确认移除 SSH 主机「${deleteTarget?.name || deleteTarget?.alias}」（ssh ${deleteTarget?.alias}）吗？这只会移除 ~/.ssh/config 托管块中的对应段，不会删除你的 SSH 密钥文件。`
            : `Remove SSH host "${deleteTarget?.name || deleteTarget?.alias}" (ssh ${deleteTarget?.alias})? This only removes its block from ~/.ssh/config and keeps your SSH key files untouched.`}
        </p>
      </Modal>
    </>
  );
}
