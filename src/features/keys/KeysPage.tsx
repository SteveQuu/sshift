import { useEffect, useMemo, useState } from "react";
import {
  AlertTriangle,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Copy,
  ExternalLink,
  KeyRound,
  Lock,
  Pencil,
  Plus,
  RefreshCw,
  Search,
  Server,
  ShieldCheck,
  Terminal,
  Trash2,
  Upload,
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
  buildSshCopyIdCmd,
  buildSshDirectLoginCmd,
  cn,
  copyToClipboard,
  deduplicateKeyFilename,
  isKeyReferencedAnywhere,
  isSshHostPreferredKey,
  keyRefMatchesKey,
  normalizeKeyPathForCompare,
  openExternalUrl,
  parseBackendError,
  pickOpenAnyFile,
  validateKeyFilename,
} from "@/lib/utils";
import { countDraftChanges, useAppStore, useI18n } from "@/stores/appStore";
import type { KeyPurpose, PlatformKind, SshKeyMeta } from "@/types/models";

const SEARCH_AUTO_THRESHOLD = 5;

function classifyKeyTab(k: SshKeyMeta): {
  isGit: boolean;
  isSshHost: boolean;
  isUnassigned: boolean;
} {
  const hasGit = k.referencedBy.length > 0;
  const hasHost = k.hostReferences.length > 0;
  const hasExt = k.externalHostReferences.length > 0;
  const isGit = hasGit || (k.declaredPurpose === "git" && !hasHost);
  const isSshHost = hasHost || k.declaredPurpose === "ssh_host" || (hasExt && !hasGit);
  const isUnassigned = !isKeyReferencedAnywhere(k) && !k.declaredPurpose;
  return { isGit, isSshHost, isUnassigned };
}

export function KeysPage({
  onOpenGenerate,
  onOpenRotate,
  onCreateProfileFromKey,
}: {
  onOpenGenerate: (defaultPurpose?: KeyPurpose) => void;
  onOpenRotate: (key: SshKeyMeta) => void;
  onCreateProfileFromKey: (key: SshKeyMeta) => void;
}) {
  const { zh, t } = useI18n();
  const keys = useAppStore((s) => s.keys);
  const health = useAppStore((s) => s.health);
  const committed = useAppStore((s) => s.committedConfig);
  const draft = useAppStore((s) => s.draftConfig);
  const refreshKeys = useAppStore((s) => s.refreshKeys);
  const setKeysFromCommand = useAppStore((s) => s.setKeysFromCommand);
  const setDraftConfig = useAppStore((s) => s.setDraftConfig);
  const syncKeyPurposeLocal = useAppStore((s) => s.syncKeyPurposeLocal);
  const loadBootstrap = useAppStore((s) => s.loadBootstrap);
  const addToast = useAppStore((s) => s.addToast);
  const scanResult = useAppStore((s) => s.scanResult);
  const navigateToRepos = useAppStore((s) => s.navigateToRepos);
  const navigateToProfile = useAppStore((s) => s.navigateToProfile);
  const openSshHostsDrawer = useAppStore((s) => s.openSshHostsDrawer);
  const setKeyPurpose = useAppStore((s) => s.setKeyPurpose);
  const pendingFocusKeyId = useAppStore((s) => s.pendingFocusKeyId);
  const consumePendingFocusKey = useAppStore((s) => s.consumePendingFocusKey);

  const [highlightKeyId, setHighlightKeyId] = useState<string | null>(null);
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [activeTab, setActiveTab] = useState<"all" | "git" | "ssh_host" | "unused" | "unsafe">("all");
  const [updatingPurposeId, setUpdatingPurposeId] = useState<string | null>(null);

  const tabCounts = useMemo(() => {
    let git = 0;
    let sshHost = 0;
    let unused = 0;
    let unsafe = 0;
    for (const k of keys) {
      const c = classifyKeyTab(k);
      if (c.isGit) git++;
      if (c.isSshHost) sshHost++;
      if (c.isUnassigned) unused++;
      if (k.hasPrivateKey && !k.permissionOk) unsafe++;
    }
    return { git, sshHost, unused, unsafe };
  }, [keys]);

  useEffect(() => {
    if (activeTab === "unsafe" && tabCounts.unsafe === 0) {
      setActiveTab("all");
    } else if (activeTab === "unused" && tabCounts.unused === 0) {
      setActiveTab("all");
    }
  }, [activeTab, tabCounts.unsafe, tabCounts.unused]);

  const resetFilters = () => {
    setSearchQuery("");
    setActiveTab("all");
  };

  const autoShowSearch = keys.length >= SEARCH_AUTO_THRESHOLD;
  const showSearchInput = keys.length > 0 && (autoShowSearch || searchOpen || Boolean(searchQuery.trim()));

  const filteredKeys = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return keys.filter((k) => {
      const c = classifyKeyTab(k);
      if (activeTab === "git" && !c.isGit) return false;
      if (activeTab === "ssh_host" && !c.isSshHost) return false;
      if (activeTab === "unused" && !c.isUnassigned) return false;
      if (activeTab === "unsafe" && !(k.hasPrivateKey && !k.permissionOk)) return false;
      if (!q) return true;
      const hay = [
        k.filename,
        k.displayPath,
        k.comment,
        k.algorithm,
        k.fingerprintSha256 ?? "",
        ...k.referencedBy.flatMap((r) => [r.profileName, r.endpointLabel, r.platform]),
        ...k.hostReferences.flatMap((h) => [h.hostName, h.alias, h.targetLabel]),
        ...k.externalHostReferences,
      ]
        .join(" ")
        .toLowerCase();
      return hay.includes(q);
    });
  }, [keys, searchQuery, activeTab]);

  // Partition into visual sections when viewing the "All" tab with multiple categories present
  const groupedAllSections = useMemo(() => {
    if (activeTab !== "all") return null;
    const gitKeys: SshKeyMeta[] = [];
    const sshHostKeys: SshKeyMeta[] = [];
    const unassignedKeys: SshKeyMeta[] = [];
    for (const k of filteredKeys) {
      const c = classifyKeyTab(k);
      if (c.isGit) {
        gitKeys.push(k);
      } else if (c.isSshHost) {
        sshHostKeys.push(k);
      } else {
        unassignedKeys.push(k);
      }
    }
    const sections = [
      {
        id: "git",
        title: zh ? "Git 平台密钥" : "Git Platform Keys",
        items: gitKeys,
      },
      {
        id: "ssh_host",
        title: zh ? "SSH 主机密钥" : "SSH Host Keys",
        items: sshHostKeys,
      },
      {
        id: "unassigned",
        title: zh ? "待分类 / 未绑定密钥" : "Unclassified / Unbound Keys",
        items: unassignedKeys,
      },
    ].filter((s) => s.items.length > 0);
    return sections.length > 1 ? sections : null;
  }, [activeTab, filteredKeys, zh]);

  const inferHostAliasFromKey = (k: SshKeyMeta): string => {
    const cleaned = k.filename
      .replace(/^id_(ed25519|rsa|ecdsa|dsa)_/i, "")
      .replace(/^(vps|server|host)_/i, "")
      .replace(/_+/g, "-")
      .replace(/^-|-$/g, "");
    return cleaned || "";
  };

  const handlePurposeChange = async (keyId: string, next: "auto" | KeyPurpose) => {
    setUpdatingPurposeId(keyId);
    try {
      const ok = await setKeyPurpose(keyId, next === "auto" ? null : next);
      if (ok) {
        const label =
          next === "auto"
            ? zh
              ? "自动"
              : "Auto"
            : next === "git"
              ? "Git"
              : zh
                ? "SSH 主机"
                : "SSH Host";
        addToast(
          "info",
          zh ? `已将密钥用途设为「${label}」` : `Key purpose updated to ${label}`,
        );
      }
    } finally {
      setUpdatingPurposeId(null);
    }
  };

  useEffect(() => {
    if (!pendingFocusKeyId) return;
    const targetId = consumePendingFocusKey();
    if (!targetId) return;
    setSearchQuery("");
    setActiveTab("all");
    setExpanded((prev) => ({ ...prev, [targetId]: true }));
    setHighlightKeyId(targetId);
  }, [pendingFocusKeyId, consumePendingFocusKey]);

  useEffect(() => {
    if (!highlightKeyId) return;
    const targetId = highlightKeyId;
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
  }, [highlightKeyId]);

  const isReadOnly = committed.protectionMode === "read_only";
  const readOnlyTip = zh
    ? "当前处于只读模式，请先前往设置页切换防串号模式"
    : "Read-only mode active; switch guard mode in Settings";

  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  const [fixingId, setFixingId] = useState<string | null>(null);
  const [copyingId, setCopyingId] = useState<string | null>(null);
  const [copiedCmdId, setCopiedCmdId] = useState<string | null>(null);
  const [restoringId, setRestoringId] = useState<string | null>(null);

  useEffect(() => {
    if (!copiedCmdId) return;
    const timer = window.setTimeout(() => {
      setCopiedCmdId((curr) => (curr === copiedCmdId ? null : curr));
    }, 1500);
    return () => window.clearTimeout(timer);
  }, [copiedCmdId]);

  const handleCopyCommand = async (badgeId: string, cmd: string, appendIpHint = false) => {
    const ok = await copyToClipboard(cmd);
    if (ok) {
      setCopiedCmdId(badgeId);
      addToast(
        "success",
        appendIpHint
          ? zh
            ? `已复制：${cmd}（粘贴后补上服务器 IP 回车即可登录）`
            : `Copied: ${cmd} (append server IP and press Enter to connect)`
          : zh
            ? `已复制：${cmd}`
            : `Copied: ${cmd}`,
      );
    } else {
      addToast("error", zh ? "复制失败，请手动复制" : "Copy failed");
    }
  };
  const [restoreModal, setRestoreModal] = useState<{
    key: SshKeyMeta;
    reason: "deleted_on_copy" | "passphrase";
    needPassphrase: boolean;
  } | null>(null);
  const [restorePassphrase, setRestorePassphrase] = useState("");
  const [restoreComment, setRestoreComment] = useState("");
  const [restoreError, setRestoreError] = useState<string | null>(null);
  const [restoringModalBusy, setRestoringModalBusy] = useState(false);
  const [renameTarget, setRenameTarget] = useState<SshKeyMeta | null>(null);
  const [renameInput, setRenameInput] = useState("");
  const [renaming, setRenaming] = useState(false);
  const [importOpen, setImportOpen] = useState(false);
  const [importSourcePath, setImportSourcePath] = useState("");
  const [importFilename, setImportFilename] = useState("");
  const [importFilenameTouched, setImportFilenameTouched] = useState(false);
  const [importPurpose, setImportPurpose] = useState<KeyPurpose>("git");
  const [importPurposeTouched, setImportPurposeTouched] = useState(false);
  const [importing, setImporting] = useState(false);
  const [importError, setImportError] = useState<string | null>(null);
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

  const openRestoreModal = (
    k: SshKeyMeta,
    reason: "deleted_on_copy" | "passphrase",
    needPassphrase: boolean,
  ) => {
    setRestoreModal({ key: k, reason, needPassphrase });
    setRestorePassphrase("");
    setRestoreComment(
      k.comment && k.comment.trim().toLowerCase() !== "no comment" ? k.comment.trim() : "",
    );
    setRestoreError(null);
  };

  const runRestorePublicKey = async (
    k: SshKeyMeta,
    opts?: { passphrase?: string; comment?: string; fromModal?: boolean },
  ) => {
    const fromModal = Boolean(opts?.fromModal);
    if (fromModal) {
      setRestoringModalBusy(true);
      setRestoreError(null);
    } else {
      setRestoringId(k.id);
    }
    try {
      const res = await api.regeneratePublicKey({
        keyId: k.id,
        passphrase: opts?.passphrase || null,
        comment: opts?.comment?.trim() || null,
        draftConfig: draft,
      });
      setKeysFromCommand(res.keys);
      void loadBootstrap({ preserveDraft: true });
      if (fromModal) {
        setRestoreModal(null);
        setRestorePassphrase("");
        setRestoreComment("");
        setRestoreError(null);
      }
      const copied = await copyToClipboard(res.publicKeyText);
      addToast(
        copied ? "success" : "info",
        res.alreadyExisted
          ? zh
            ? `${k.filename}.pub 已存在（未覆盖原文件）${copied ? "，已直接复制公钥" : ""}`
            : `${k.filename}.pub already exists (kept intact)${copied ? " and copied" : ""}`
          : zh
            ? `已重新生成 ~/.ssh/${k.filename}.pub${copied ? " 并复制公钥" : ""}`
            : `Restored ~/.ssh/${k.filename}.pub${copied ? " and copied public key" : ""}`,
      );
    } catch (err) {
      const parsed = parseBackendError(err);
      if (parsed.code === "PASSPHRASE_REQUIRED") {
        if (!fromModal) {
          openRestoreModal(k, "passphrase", true);
        } else {
          setRestoreModal((prev) => (prev ? { ...prev, needPassphrase: true } : prev));
          setRestoreError(
            zh
              ? "该私钥已设置密码短语，请输入密码短语后再恢复公钥"
              : "This private key is encrypted; enter its passphrase to restore .pub",
          );
        }
      } else if (fromModal) {
        const low = parsed.message.toLowerCase();
        setRestoreError(
          low.includes("incorrect passphrase")
            ? zh
              ? "密码短语不正确，请重新输入"
              : "Incorrect passphrase. Please try again."
            : parsed.message,
        );
      } else {
        addToast("error", parsed.message);
      }
    } finally {
      if (fromModal) {
        setRestoringModalBusy(false);
      } else {
        setRestoringId(null);
      }
    }
  };

  const handleTriggerRestore = async (k: SshKeyMeta) => {
    if (isReadOnly) {
      addToast("warning", readOnlyTip);
      return;
    }
    if (k.hasPassphrase === true) {
      openRestoreModal(k, "passphrase", true);
      return;
    }
    await runRestorePublicKey(k);
  };

  const handleCopyPub = async (k: SshKeyMeta) => {
    if (!k.publicKeyText) {
      if (k.hasPrivateKey) {
        await handleTriggerRestore(k);
      } else {
        addToast("warning", t.keys.noPubContent);
      }
      return;
    }
    setCopyingId(k.id);
    try {
      const livePub = await api.readPublicKey(k.id);
      if (!livePub) {
        await refreshKeys();
        const fresh = useAppStore.getState().keys.find((item) => item.id === k.id);
        if (fresh?.hasPrivateKey) {
          openRestoreModal(fresh, "deleted_on_copy", fresh.hasPassphrase === true);
        } else {
          addToast(
            "warning",
            zh
              ? `未在磁盘找到 ~/.ssh/${k.filename}.pub，已刷新密钥列表`
              : `~/.ssh/${k.filename}.pub was not found on disk; key list refreshed`,
          );
        }
        return;
      }
      const ok = await copyToClipboard(livePub);
      if (livePub !== k.publicKeyText) {
        void refreshKeys();
      }
      addToast(
        ok ? "success" : "error",
        ok
          ? `${t.common.copied}: ${k.filename}.pub`
          : zh
            ? "复制失败，请重试"
            : "Failed to copy to clipboard",
      );
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    } finally {
      setCopyingId(null);
    }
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

  const renameTrimmed = renameInput.trim();
  const renameValidation = useMemo((): {
    valid: boolean;
    error: string | null;
    isUnchanged: boolean;
  } => {
    if (!renameTarget) return { valid: false, error: null, isUnchanged: false };
    if (!renameTrimmed) {
      return { valid: false, error: null, isUnchanged: false };
    }
    if (renameTrimmed === renameTarget.filename) {
      return { valid: false, error: null, isUnchanged: true };
    }
    const fnErr = validateKeyFilename(renameTrimmed);
    if (fnErr === "invalid") {
      return {
        valid: false,
        error: zh
          ? "文件名不能包含路径分隔符、空格、..、以 . 开头或以 .pub 结尾"
          : "Cannot contain slashes, spaces, '..', start with '.', or end with '.pub'",
        isUnchanged: false,
      };
    }
    if (fnErr === "reserved") {
      return {
        valid: false,
        error: zh
          ? "该名称为 OpenSSH 保留文件名，不能用作密钥名"
          : "Reserved OpenSSH filename cannot be used as a key name",
        isUnchanged: false,
      };
    }
    const isCaseOnly = renameTrimmed.toLowerCase() === renameTarget.filename.toLowerCase();
    if (!isCaseOnly) {
      const conflict = keys.some(
        (k) => k.id !== renameTarget.id && k.filename.toLowerCase() === renameTrimmed.toLowerCase(),
      );
      if (conflict) {
        return {
          valid: false,
          error: zh
            ? `已存在同名密钥 ~/.ssh/${renameTrimmed}，请换一个名字`
            : `Key ~/.ssh/${renameTrimmed} already exists`,
          isUnchanged: false,
        };
      }
    }
    return { valid: true, error: null, isUnchanged: false };
  }, [renameTarget, renameTrimmed, keys, zh]);

  const handleRename = async () => {
    if (!renameTarget || !renameValidation.valid) return;
    const oldTarget = renameTarget;
    const newName = renameTrimmed;
    setRenaming(true);
    try {
      const res = await api.renameKey(oldTarget.id, newName);
      const renamedMeta = res.keys.find((k) => k.filename === newName);
      const newDisplayPath = renamedMeta?.displayPath ?? `~/.ssh/${newName}`;
      const newPubDisplay = `${newDisplayPath}.pub`;

      setExpanded((prev) => {
        if (!(oldTarget.id in prev)) return prev;
        const next = { ...prev };
        next[newName] = prev[oldTarget.id];
        if (newName !== oldTarget.id) {
          delete next[oldTarget.id];
        }
        return next;
      });

      const storeState = useAppStore.getState();
      const hasDraft = countDraftChanges(storeState.committedConfig, storeState.draftConfig) > 0;
      if (hasDraft) {
        const nextDraft = structuredClone(storeState.draftConfig);
        const ci = storeState.health?.os !== "linux";
        const homeDir = storeState.health?.homeDir;
        const normCmp = (v: string) => {
          const n = normalizeKeyPathForCompare(v);
          return ci ? n.toLowerCase() : n;
        };
        const oldPubCandidates = new Set<string>(
          [
            `${oldTarget.displayPath}.pub`,
            `${oldTarget.path}.pub`,
            oldTarget.publicKeyPath ?? "",
          ]
            .filter(Boolean)
            .map(normCmp),
        );
        const matchesSigning = (raw: string | null | undefined) => {
          const n = normCmp(raw ?? "");
          return Boolean(n && oldPubCandidates.has(n));
        };

        for (const profile of nextDraft.profiles) {
          for (const ep of profile.endpoints) {
            if (keyRefMatchesKey(oldTarget, ep.keyId, ep.keyPath, { caseInsensitive: ci, homeDir })) {
              ep.keyId = newName;
              ep.keyPath = newDisplayPath;
            }
          }
          if (matchesSigning(profile.signingKeyPath)) {
            profile.signingKeyPath = newPubDisplay;
          }
        }
        for (const host of nextDraft.sshHosts ?? []) {
          if (keyRefMatchesKey(oldTarget, host.keyId, host.keyPath, { caseInsensitive: ci, homeDir })) {
            host.keyId = newName;
            host.keyPath = newDisplayPath;
          }
        }
        nextDraft.keyPurposes = { ...(res.config.keyPurposes ?? {}) };
        await setDraftConfig(nextDraft);
        await loadBootstrap({ preserveDraft: true });
        await refreshKeys();
      } else {
        await loadBootstrap();
      }

      setRenameTarget(null);
      setRenameInput("");
      setHighlightKeyId(newName);

      const syncParts: string[] = [];
      if (res.updatedEndpoints > 0) {
        syncParts.push(zh ? `${res.updatedEndpoints} 个 Git 账号端点` : `${res.updatedEndpoints} Git endpoint(s)`);
      }
      if (res.updatedHosts > 0) {
        syncParts.push(zh ? `${res.updatedHosts} 台 SSH 主机` : `${res.updatedHosts} SSH host(s)`);
      }
      if (res.updatedSigning > 0) {
        syncParts.push(zh ? `${res.updatedSigning} 项提交签名` : `${res.updatedSigning} signing key(s)`);
      }
      addToast(
        "success",
        syncParts.length > 0
          ? zh
            ? `已重命名为 ${newName}，并同步更新 ${syncParts.join("、")}${res.snapshotId ? "（已创建快照）" : ""}`
            : `Renamed to ${newName} and updated ${syncParts.join(", ")}${res.snapshotId ? " (snapshot saved)" : ""}`
          : zh
            ? `已将密钥重命名为 ${newName}`
            : `Renamed key to ${newName}`,
      );
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    } finally {
      setRenaming(false);
    }
  };

  const openImportModal = () => {
    setImportSourcePath("");
    setImportFilename("");
    setImportFilenameTouched(false);
    setImportPurpose(activeTab === "ssh_host" ? "ssh_host" : "git");
    setImportPurposeTouched(false);
    setImportError(null);
    setImportOpen(true);
  };

  const suggestImportedFilename = (rawPath: string) => {
    const normalized = rawPath.trim().replace(/\\/g, "/");
    const base = normalized.split("/").pop() ?? "";
    const stripped = base.replace(/\.(pem|key)$/i, "");
    const cleaned = stripped
      .replace(/\s+/g, "_")
      .replace(/[^A-Za-z0-9._-]+/g, "_")
      .replace(/^\.+/, "")
      .replace(/\.pub$/i, "")
      .replace(/_+/g, "_")
      .replace(/^_|_$/g, "");
    const fallback = cleaned && !validateKeyFilename(cleaned) ? cleaned : "id_ed25519_imported";
    return deduplicateKeyFilename(
      fallback,
      keys.map((k) => k.filename),
    );
  };

  const handlePickImportKeyFile = async () => {
    try {
      const picked = await pickOpenAnyFile(
        zh ? "选择要导入的 SSH 私钥文件" : "Select SSH Private Key File to Import",
      );
      if (!picked) return;
      setImportSourcePath(picked);
      setImportError(null);
      if (!importFilenameTouched) {
        setImportFilename(suggestImportedFilename(picked));
      }
      if (!importPurposeTouched && /\.(pem|key)$/i.test(picked.trim())) {
        setImportPurpose("ssh_host");
      }
    } catch (err) {
      setImportError(parseBackendError(err).message);
    }
  };

  const importValidation = useMemo(() => {
    const src = importSourcePath.trim();
    const fname = importFilename.trim();
    if (!src) {
      return { valid: false, sourceError: null as string | null, nameError: null as string | null };
    }
    const lowSrc = src.toLowerCase();
    if (lowSrc.endsWith(".ppk")) {
      return {
        valid: false,
        sourceError: zh
          ? "OpenSSH 不支持直接读取 PuTTY .ppk 格式，请先使用 PuTTYgen 转换为 OpenSSH 格式后再导入。"
          : "PuTTY .ppk format is not supported directly by OpenSSH. Convert it to OpenSSH format first.",
        nameError: null,
      };
    }
    if (lowSrc.endsWith(".pub")) {
      return {
        valid: false,
        sourceError: zh
          ? "你选择的是 .pub 公钥文件，请选择对应的私钥文件（导入时会自动带入同目录的 .pub）。"
          : "Selected file is a .pub public key. Pick the private key file instead (sibling .pub is copied automatically).",
        nameError: null,
      };
    }
    if (/\.(zip|tar|gz|tgz|7z|rar)$/i.test(lowSrc)) {
      return {
        valid: false,
        sourceError: zh
          ? "暂不支持直接导入压缩包，请先解压后再选择里面的私钥文件。"
          : "Compressed archives are not supported directly. Extract the private key file first.",
        nameError: null,
      };
    }
    if (!fname) {
      return { valid: false, sourceError: null, nameError: null };
    }
    const fnErr = validateKeyFilename(fname);
    if (fnErr === "invalid") {
      return {
        valid: false,
        sourceError: null,
        nameError: zh
          ? "文件名不能包含路径分隔符、空格、..、以 . 开头或以 .pub 结尾"
          : "Cannot contain slashes, spaces, '..', start with '.', or end with '.pub'",
      };
    }
    if (fnErr === "reserved") {
      return {
        valid: false,
        sourceError: null,
        nameError: zh
          ? "该名称为 OpenSSH 保留文件名，不能用作密钥名"
          : "Reserved OpenSSH filename cannot be used",
      };
    }
    const conflict = keys.some((k) => k.filename.toLowerCase() === fname.toLowerCase());
    if (conflict) {
      return {
        valid: false,
        sourceError: null,
        nameError: zh
          ? `已存在同名密钥 ~/.ssh/${fname}，请换一个名字`
          : `Key ~/.ssh/${fname} already exists`,
      };
    }
    return { valid: true, sourceError: null, nameError: null };
  }, [importSourcePath, importFilename, keys, zh]);

  const handleImportKey = async () => {
    if (!importValidation.valid || isReadOnly) return;
    setImporting(true);
    setImportError(null);
    try {
      const res = await api.importKey({
        sourcePath: importSourcePath.trim(),
        filename: importFilename.trim(),
        purpose: importPurpose,
        draftConfig: draft,
      });
      setKeysFromCommand(res.keys);
      syncKeyPurposeLocal(res.key.filename, importPurpose);
      void loadBootstrap({ preserveDraft: true });
      setImportOpen(false);
      setImportSourcePath("");
      setImportFilename("");
      setImportFilenameTouched(false);
      if (
        (activeTab === "git" && importPurpose === "ssh_host") ||
        (activeTab === "ssh_host" && importPurpose === "git") ||
        activeTab === "unused" ||
        activeTab === "unsafe"
      ) {
        setActiveTab(importPurpose);
      }
      setHighlightKeyId(res.key.filename);

      const name = res.key.filename;
      if (res.copiedSiblingPub) {
        addToast(
          "success",
          zh
            ? `已导入 ~/.ssh/${name}（已同步复制同名 .pub 并设为 0600 权限）`
            : `Imported ~/.ssh/${name} with sibling .pub (0600)`,
        );
      } else if (res.generatedPub) {
        addToast(
          "success",
          zh
            ? `已导入 ~/.ssh/${name}，并自动生成对应 .pub 公钥（0600 权限）`
            : `Imported ~/.ssh/${name} and auto-generated .pub (0600)`,
        );
      } else if (res.needsPassphraseForPub) {
        addToast(
          "info",
          zh
            ? `已导入加密私钥 ~/.ssh/${name}（0600 权限）；如需生成 .pub，可点击「恢复公钥」解锁导出`
            : `Imported encrypted private key ~/.ssh/${name} (0600); click Restore .pub anytime to export .pub`,
        );
      } else {
        addToast(
          "success",
          zh ? `已导入 ~/.ssh/${name}（0600 权限）` : `Imported ~/.ssh/${name} (0600)`,
        );
      }
    } catch (err) {
      setImportError(parseBackendError(err).message);
    } finally {
      setImporting(false);
    }
  };

  const handleDelete = async () => {
    if (!deleteTarget) return;
    setDeleting(true);
    try {
      const updatedKeys = await api.deleteKey(deleteTarget.id, confirmName.trim(), draft);
      setKeysFromCommand(updatedKeys);
      syncKeyPurposeLocal(deleteTarget.id, null);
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
          <div className="mt-0.5 flex flex-wrap items-center gap-x-2.5 gap-y-1">
            <p className="text-[12.5px] text-muted-foreground">{t.keys.subtitle}</p>
            <span className="inline-flex items-center gap-1 text-[11px] font-medium text-emerald-700 dark:text-emerald-400">
              <ShieldCheck className="h-3.5 w-3.5 shrink-0" />
              {t.keys.privateZeroNotice}
            </span>
          </div>
        </div>
        <div className="flex items-center gap-2 shrink-0">
          {keys.length > 0 && !autoShowSearch && (
            <Button
              variant={showSearchInput ? "secondary" : "outline"}
              size="icon"
              aria-label={zh ? "搜索密钥" : "Search keys"}
              title={zh ? "搜索密钥" : "Search keys"}
              onClick={() => {
                if (showSearchInput) {
                  setSearchOpen(false);
                  setSearchQuery("");
                } else {
                  setSearchOpen(true);
                }
              }}
            >
              <Search className="h-3.5 w-3.5" />
            </Button>
          )}
          <Button
            variant="outline"
            disabled={isReadOnly}
            title={
              isReadOnly
                ? readOnlyTip
                : zh
                  ? "从本机任意目录导入已有私钥（支持无后缀 / .pem / .key），安全复制到 ~/.ssh/ 并修复 0600 权限"
                  : "Import an existing private key (extensionless / .pem / .key) into ~/.ssh/ with 0600 permissions"
            }
            onClick={openImportModal}
          >
            <Upload className="h-3.5 w-3.5" />
            {zh ? "导入已有密钥" : "Import Key"}
          </Button>
          <Button
            disabled={isReadOnly}
            title={isReadOnly ? readOnlyTip : undefined}
            onClick={() => onOpenGenerate(activeTab === "ssh_host" ? "ssh_host" : "git")}
          >
            <Plus className="h-3.5 w-3.5" />
            {activeTab === "ssh_host"
              ? zh
                ? "新建主机密钥"
                : "New Host Key"
              : t.keys.generateBtn}
          </Button>
        </div>
      </div>

      {/* Persistent purpose tabs + optional search input */}
      {keys.length > 0 && (
        <div className="flex flex-wrap items-center justify-between gap-2.5">
          <SegmentedControl<"all" | "git" | "ssh_host" | "unused" | "unsafe">
            size="sm"
            value={activeTab}
            onChange={setActiveTab}
            options={[
              { value: "all", label: t.common.all, badge: keys.length },
              { value: "git", label: "Git", badge: tabCounts.git },
              { value: "ssh_host", label: zh ? "SSH 主机" : "SSH Host", badge: tabCounts.sshHost },
              ...(tabCounts.unused > 0
                ? [
                    {
                      value: "unused" as const,
                      label: zh ? "待分类" : "Unclassified",
                      badge: tabCounts.unused,
                    },
                  ]
                : []),
              ...(tabCounts.unsafe > 0
                ? [
                    {
                      value: "unsafe" as const,
                      label: zh ? "权限异常" : "Unsafe",
                      badge: tabCounts.unsafe,
                    },
                  ]
                : []),
            ]}
          />

          {showSearchInput && (
            <div className="relative min-w-[200px] flex-1 max-w-sm">
              <Search className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 h-3.5 w-3.5 text-muted-foreground" />
              <Input
                autoFocus={searchOpen && !autoShowSearch}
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
                    ? "搜索文件名、备注、平台、账号或 SSH 主机..."
                    : "Search filename, comment, platform, profile, or host..."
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
            onClick={() => onOpenGenerate("git")}
          >
            <Plus className="h-3.5 w-3.5" />
            {t.keys.generateBtn}
          </Button>
        </Card>
      ) : filteredKeys.length === 0 ? (
        <Card className="px-6 py-12 text-center">
          <p className="text-[13px] text-muted-foreground">
            {activeTab === "ssh_host" && !searchQuery.trim()
              ? zh
                ? "还没有 SSH 主机密钥"
                : "No SSH host keys yet"
              : activeTab === "git" && !searchQuery.trim()
                ? zh
                  ? "还没有 Git 平台密钥"
                  : "No Git platform keys yet"
                : zh
                  ? "没有匹配的 SSH 密钥"
                  : "No matching SSH keys"}
          </p>
          <div className="mt-3 flex items-center justify-center gap-2">
            {(activeTab === "ssh_host" || activeTab === "git") && !searchQuery.trim() && (
              <Button
                size="xs"
                disabled={isReadOnly}
                title={isReadOnly ? readOnlyTip : undefined}
                onClick={() => onOpenGenerate(activeTab === "ssh_host" ? "ssh_host" : "git")}
              >
                <Plus className="h-3 w-3" />
                {activeTab === "ssh_host"
                  ? zh
                    ? "新建主机密钥"
                    : "New Host Key"
                  : zh
                    ? "新建 Git 密钥"
                    : "New Git Key"}
              </Button>
            )}
            {(searchQuery.trim() || activeTab !== "all") && (
              <Button variant="outline" size="xs" onClick={resetFilters}>
                {searchQuery.trim()
                  ? zh
                    ? "清除筛选"
                    : "Clear filters"
                  : zh
                    ? "查看全部密钥"
                    : "View all keys"}
              </Button>
            )}
          </div>
        </Card>
      ) : (
        (() => {
          const renderKeyCard = (k: SshKeyMeta) => {
            const isOpen = Boolean(expanded[k.id]);
            const hasGitRefs = k.referencedBy.length > 0;
            const hasHostRefs = k.hostReferences.length > 0;
            const hasExternalRefs = k.externalHostReferences.length > 0;
            const inManagedUse = hasGitRefs || hasHostRefs;
            const anyUse = inManagedUse || hasExternalRefs;
            const isSshHostKey = isSshHostPreferredKey(k);
            const gitPlatforms: PlatformKind[] = Array.from(
              new Set(k.referencedBy.map((r) => r.platform ?? "custom")),
            );
            const preferHostAction = !inManagedUse && isSshHostKey;
            const firstLinkedHost = hasHostRefs
              ? (draft.sshHosts ?? []).find((h) => h.id === k.hostReferences[0].hostId) ?? null
              : null;
            const committedLinkedHost = firstLinkedHost
              ? (committed.sshHosts ?? []).find((h) => h.id === firstLinkedHost.id) ?? null
              : null;
            const linkedHostAliasSynced = Boolean(
              firstLinkedHost &&
                committedLinkedHost &&
                firstLinkedHost.enabled &&
                committedLinkedHost.enabled &&
                committedLinkedHost.alias.trim() === firstLinkedHost.alias.trim() &&
                committedLinkedHost.hostname.trim() === firstLinkedHost.hostname.trim() &&
                committedLinkedHost.port === firstLinkedHost.port &&
                committedLinkedHost.user.trim() === firstLinkedHost.user.trim() &&
                committedLinkedHost.keyPath.trim() === firstLinkedHost.keyPath.trim(),
            );
            const firstSafeExternalAlias =
              k.externalHostReferences.find(
                (p) => p && !p.startsWith("-") && /^[A-Za-z0-9._-]+$/.test(p),
              ) ?? null;
            const keyDisplayPath = k.displayPath || `~/.ssh/${k.filename}`;
            const directLoginCmd = buildSshDirectLoginCmd({
              keyPath: keyDisplayPath,
              user: firstLinkedHost?.user,
              hostname: firstLinkedHost?.hostname,
              port: firstLinkedHost?.port,
              proxyJump: firstLinkedHost?.proxyJump,
            });
            const aliasLoginCmd =
              firstLinkedHost && linkedHostAliasSynced
                ? `ssh ${firstLinkedHost.alias}`
                : !firstLinkedHost && firstSafeExternalAlias
                  ? `ssh ${firstSafeExternalAlias}`
                  : null;
            const primaryLoginCmd = aliasLoginCmd ?? directLoginCmd;
            const needsIpHint = !aliasLoginCmd && !firstLinkedHost?.hostname?.trim();
            const sshCopyIdCmd = buildSshCopyIdCmd({
              pubPath: `~/.ssh/${k.filename}.pub`,
              user: firstLinkedHost?.user,
              hostname: firstLinkedHost?.hostname,
              port: firstLinkedHost?.port,
            });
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
                      <div className="flex flex-wrap items-start justify-between gap-2.5">
                        <div className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5 pt-0.5">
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
                          {/* Clear usage / purpose badges (Git platform vs SSH host vs external vs unbound) */}
                          {gitPlatforms.slice(0, 2).map((pk) => (
                            <Badge key={`plat-${pk}`} variant="outline" className="gap-1">
                              <PlatformIcon platform={pk} className="h-3 w-3 opacity-85" />
                              <span>
                                {pk === "custom"
                                  ? zh
                                    ? "自建 Git"
                                    : "Git"
                                  : PLATFORM_PRESETS[pk].label}
                              </span>
                            </Badge>
                          ))}
                          {hasHostRefs && (
                            <Badge variant="info" className="gap-1">
                              <Server className="h-3 w-3" />
                              <span>{zh ? "SSH 主机" : "SSH Host"}</span>
                            </Badge>
                          )}
                          {!hasHostRefs && hasExternalRefs && (
                            <Badge variant="outline" className="gap-1">
                              <Terminal className="h-3 w-3 opacity-75" />
                              <span>{zh ? "外部 SSH" : "External SSH"}</span>
                            </Badge>
                          )}
                          {!anyUse && k.declaredPurpose === "ssh_host" && (
                            <Badge variant="info" className="gap-1">
                              <Server className="h-3 w-3" />
                              <span>{zh ? "SSH 主机 · 待绑定" : "SSH Host · Unbound"}</span>
                            </Badge>
                          )}
                          {!anyUse && k.declaredPurpose === "git" && (
                            <Badge variant="outline" className="gap-1">
                              <span>{zh ? "Git · 待绑定" : "Git · Unbound"}</span>
                            </Badge>
                          )}
                          {!k.hasPrivateKey && <Badge variant="info">{t.keys.pubOnly}</Badge>}
                          {k.hasPrivateKey && !k.publicKeyText && (
                            <Badge
                              variant="warning"
                              title={
                                zh
                                  ? "未找到对应的 .pub 公钥文件，但私钥完好，可点击「恢复公钥」无损重新生成（指纹不变）"
                                  : "Missing .pub file while the private key is intact — click Restore .pub to regenerate without changing the fingerprint"
                              }
                            >
                              <AlertTriangle className="h-3 w-3" />
                              {zh ? "缺少 .pub" : "Missing .pub"}
                            </Badge>
                          )}
                          {k.hasPrivateKey && !k.permissionOk && (
                            <Badge
                              variant="destructive"
                              title={
                                zh
                                  ? `当前权限为 ${k.permissionMode}，其他用户可能读取，OpenSSH 会拒绝使用；点击「修复权限」可改为仅自己可读写（0600）`
                                  : `Permission is too open (${k.permissionMode}) and OpenSSH may reject this key; click Fix Permissions to set 0600`
                              }
                            >
                              <AlertTriangle className="h-3 w-3" />
                              <span>{zh ? "权限过宽" : "Perm Too Open"}</span>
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
                              className="cursor-pointer rounded-full focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                            >
                              <Badge variant="outline" className="hover:border-foreground/30 transition-colors">
                                <span className="font-mono">
                                  {scanResult.keyRepoCounts[k.id]}
                                </span>{" "}
                                {t.profiles.reposCount}
                              </Badge>
                            </button>
                          )}
                          {!anyUse && !k.declaredPurpose && (
                            <Badge variant="outline">{zh ? "待绑定" : "Unbound"}</Badge>
                          )}
                        </div>

                        {/* Key actions — always pinned top-right */}
                        <div className="flex shrink-0 flex-wrap items-center gap-1.5">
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
                          {!k.publicKeyText && k.hasPrivateKey ? (
                            <Button
                              variant="subtle"
                              size="xs"
                              disabled={isReadOnly || restoringId === k.id}
                              title={
                                isReadOnly
                                  ? readOnlyTip
                                  : zh
                                    ? `从私钥无损重新生成 ~/.ssh/${k.filename}.pub 并复制公钥（指纹不变）`
                                    : `Restore ~/.ssh/${k.filename}.pub from private key and copy (fingerprint unchanged)`
                              }
                              onClick={() => void handleTriggerRestore(k)}
                            >
                              <KeyRound className="h-3 w-3" />
                              {restoringId === k.id
                                ? zh
                                  ? "恢复中..."
                                  : "Restoring..."
                                : zh
                                  ? "恢复公钥"
                                  : "Restore .pub"}
                            </Button>
                          ) : (
                            <Button
                              variant="outline"
                              size="xs"
                              disabled={!k.publicKeyText || copyingId === k.id}
                              title={!k.publicKeyText ? t.keys.noPubContent : undefined}
                              onClick={() => void handleCopyPub(k)}
                            >
                              <Copy className="h-3 w-3" />
                              {copyingId === k.id ? "..." : t.keys.copyPub}
                            </Button>
                          )}
                          {isSshHostKey && k.hasPrivateKey && (
                            <Button
                              variant="outline"
                              size="xs"
                              title={
                                zh
                                  ? `一键复制登录命令：${primaryLoginCmd}`
                                  : `Copy SSH login command: ${primaryLoginCmd}`
                              }
                              onClick={() =>
                                void handleCopyCommand(
                                  `${k.id}:login-top`,
                                  primaryLoginCmd,
                                  needsIpHint,
                                )
                              }
                            >
                              {copiedCmdId === `${k.id}:login-top` ? (
                                <Check className="h-3 w-3 text-emerald-500" />
                              ) : (
                                <Terminal className="h-3 w-3" />
                              )}
                              {zh ? "登录命令" : "SSH Cmd"}
                            </Button>
                          )}
                          {inManagedUse ? (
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
                          ) : k.hasPrivateKey && preferHostAction ? (
                            <Button
                              variant="outline"
                              size="xs"
                              disabled={isReadOnly}
                              title={isReadOnly ? readOnlyTip : undefined}
                              onClick={() =>
                                openSshHostsDrawer({
                                  createWithKey: {
                                    keyId: k.id,
                                    keyPath: k.displayPath,
                                    suggestedName: inferHostAliasFromKey(k),
                                  },
                                })
                              }
                            >
                              <Server className="h-3 w-3" />
                              {zh ? "绑定主机" : "Link Host"}
                            </Button>
                          ) : k.hasPrivateKey ? (
                            <>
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
                              {!anyUse && !k.declaredPurpose && (
                                <Button
                                  variant="outline"
                                  size="xs"
                                  disabled={isReadOnly}
                                  title={isReadOnly ? readOnlyTip : undefined}
                                  onClick={() =>
                                    openSshHostsDrawer({
                                      createWithKey: {
                                        keyId: k.id,
                                        keyPath: k.displayPath,
                                        suggestedName: inferHostAliasFromKey(k),
                                      },
                                    })
                                  }
                                >
                                  <Server className="h-3 w-3" />
                                  {zh ? "绑定主机" : "Link Host"}
                                </Button>
                              )}
                            </>
                          ) : null}
                          <Button
                            variant="ghost"
                            size="icon-sm"
                            disabled={isReadOnly}
                            className="text-muted-foreground enabled:hover:text-foreground"
                            onClick={() => {
                              setRenameTarget(k);
                              setRenameInput(k.filename);
                            }}
                            aria-label={zh ? "重命名密钥" : "Rename key"}
                            title={
                              isReadOnly
                                ? readOnlyTip
                                : zh
                                  ? "重命名密钥文件（同步更新已关联的账号与 SSH 主机）"
                                  : "Rename key file (syncs linked profiles and SSH hosts)"
                            }
                          >
                            <Pencil className="h-3.5 w-3.5" />
                          </Button>
                          <Button
                            variant="ghost"
                            size="icon-sm"
                            disabled={isReadOnly}
                            className={cn(
                              inManagedUse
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
                                : inManagedUse
                                  ? zh
                                    ? "此密钥正被账号或 SSH 主机引用，点击查看详情（受保护无法直接删除）"
                                    : "Referenced by profile(s) or SSH host(s) — click to inspect protection"
                                  : t.common.delete
                            }
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                          </Button>
                        </div>
                      </div>

                      <div className="flex flex-wrap items-center gap-x-3.5 gap-y-0.5 text-[11.5px] text-muted-foreground">
                        <span className="font-mono break-all">{k.displayPath}</span>
                        {k.hasPrivateKey && k.permissionOk && (
                          <span
                            className="inline-flex items-center gap-1 font-mono text-[10.5px] text-emerald-700/90 dark:text-emerald-400/90"
                            title={
                              zh
                                ? `私钥文件权限安全（${k.permissionMode}，仅当前用户可读写），符合 OpenSSH 要求`
                                : `Private key permission is secure (${k.permissionMode}, owner-only)`
                            }
                          >
                            <CheckCircle2 className="h-3 w-3 shrink-0" />
                            <span>{k.permissionMode}</span>
                          </span>
                        )}
                        {k.comment && k.comment.trim().toLowerCase() !== "no comment" && (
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

                      {anyUse && (
                        <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                          <span className="shrink-0 text-[11px] text-muted-foreground">
                            {t.keys.referencedBy}:
                          </span>
                          {hasGitRefs && (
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
                          )}
                          {hasHostRefs && (
                            <OverflowChipList
                              items={k.hostReferences}
                              maxVisible={3}
                              getHiddenLabel={(ref) => `${ref.hostName} (ssh ${ref.alias})`}
                              renderItem={(ref) => (
                                <button
                                  key={`host-${ref.hostId}`}
                                  type="button"
                                  onClick={() => openSshHostsDrawer({ focusHostId: ref.hostId })}
                                  title={`${ref.hostName} · ${ref.targetLabel} · ${zh ? "点击在 SSH 主机中管理" : "Manage in SSH Hosts"}`}
                                  className="inline-flex max-w-full items-center gap-1.5 rounded-full border border-sky-500/25 bg-sky-500/[0.08] px-2 py-0.5 text-[11px] text-sky-800 dark:text-sky-300 hover:border-sky-500/45 hover:bg-sky-500/[0.14] cursor-pointer transition-colors"
                                >
                                  <Server className="h-3 w-3 shrink-0" />
                                  <span className="truncate max-w-[140px] font-medium">
                                    {ref.hostName}
                                  </span>
                                  <span className="truncate max-w-[160px] font-mono text-[10.5px] opacity-80">
                                    ssh {ref.alias}
                                  </span>
                                </button>
                              )}
                            />
                          )}
                          {hasExternalRefs && (
                            <OverflowChipList
                              items={k.externalHostReferences}
                              maxVisible={3}
                              getHiddenLabel={(hostPat) => `Host ${hostPat}`}
                              renderItem={(hostPat) => (
                                <button
                                  key={`ext-${hostPat}`}
                                  type="button"
                                  onClick={() => openSshHostsDrawer()}
                                  title={
                                    zh
                                      ? `在 ~/.ssh/config 托管块外的 Host ${hostPat} 中被引用，点击可打开 SSH 主机抽屉导入`
                                      : `Referenced by unmanaged Host ${hostPat} in ~/.ssh/config`
                                  }
                                  className="inline-flex max-w-full items-center gap-1 rounded-full border border-border bg-muted/45 px-2 py-0.5 font-mono text-[10.5px] text-muted-foreground hover:border-foreground/30 hover:text-foreground cursor-pointer transition-colors"
                                >
                                  <Terminal className="h-2.5 w-2.5 shrink-0" />
                                  <span className="truncate max-w-[150px]">{hostPat}</span>
                                </button>
                              )}
                            />
                          )}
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
                      ) : k.hasPrivateKey ? (
                        <div className="flex flex-wrap items-center justify-between gap-2 rounded-[7px] border border-amber-500/30 bg-amber-500/[0.08] px-3 py-2 text-[11.5px] text-amber-900 dark:text-amber-200">
                          <span>
                            {zh
                              ? `未找到 ~/.ssh/${k.filename}.pub，但私钥完好；可无损重新导出同名 .pub（指纹不变，无需重新上传到平台或服务器）。`
                              : `~/.ssh/${k.filename}.pub is missing, but the private key is intact. Regenerating restores the exact same public key & fingerprint.`}
                          </span>
                          <Button
                            variant="outline"
                            size="xs"
                            disabled={isReadOnly || restoringId === k.id}
                            title={isReadOnly ? readOnlyTip : undefined}
                            onClick={() => void handleTriggerRestore(k)}
                          >
                            <KeyRound className="h-3 w-3" />
                            {restoringId === k.id
                              ? zh
                                ? "恢复中..."
                                : "Restoring..."
                              : zh
                                ? "重新生成并复制公钥"
                                : "Restore & Copy .pub"}
                          </Button>
                        </div>
                      ) : (
                        <p className="text-[11.5px] text-muted-foreground">{t.keys.noPubContent}</p>
                      )}
                    </div>

                    {/* Key purpose classification & contextual bind action */}
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="text-[11px] text-muted-foreground">
                          {zh ? "用途分类：" : "Purpose:"}
                        </span>
                        <span title={isReadOnly ? readOnlyTip : undefined}>
                          <SegmentedControl<"auto" | KeyPurpose>
                            size="sm"
                            disabled={isReadOnly || updatingPurposeId === k.id}
                            value={k.declaredPurpose ?? "auto"}
                            onChange={(v) => {
                              if (isReadOnly || updatingPurposeId === k.id) return;
                              void handlePurposeChange(k.id, v);
                            }}
                            options={[
                              { value: "auto", label: zh ? "自动" : "Auto" },
                              { value: "git", label: "Git" },
                              { value: "ssh_host", label: zh ? "SSH 主机" : "SSH Host" },
                            ]}
                          />
                        </span>
                        <span className="text-[10.5px] text-muted-foreground/80">
                          {zh
                            ? "标记为「SSH 主机」后，新建 Git 账号档案时默认不会出现此密钥"
                            : "Keys marked SSH Host are hidden by default when creating Git profiles"}
                        </span>
                      </div>
                      {k.hasPrivateKey && !isReadOnly && (
                        <div className="flex items-center gap-1.5">
                          {((isSshHostKey && inManagedUse) ||
                            (!isSshHostKey && !hasGitRefs && k.declaredPurpose !== "git")) && (
                            <Button
                              variant="outline"
                              size="xs"
                              onClick={() =>
                                openSshHostsDrawer({
                                  createWithKey: {
                                    keyId: k.id,
                                    keyPath: k.displayPath,
                                    suggestedName: inferHostAliasFromKey(k),
                                  },
                                })
                              }
                            >
                              <Server className="h-3 w-3" />
                              {isSshHostKey
                                ? zh
                                  ? "绑定更多主机"
                                  : "Link Another Host"
                                : zh
                                  ? "绑定为 SSH 主机"
                                  : "Link as SSH Host"}
                            </Button>
                          )}
                        </div>
                      )}
                    </div>

                    {isSshHostKey ? (
                      <div className="divide-y divide-border/70 rounded-[7px] border border-border/75 bg-card/70">
                        {k.hasPrivateKey && (
                          <div className="flex flex-wrap items-center justify-between gap-2 px-3 py-2">
                            <div className="min-w-0 flex-1 space-y-0.5">
                              <div className="text-[11px] font-medium text-foreground/85">
                                {zh
                                  ? "快捷登录命令（可直接粘到任意终端使用）"
                                  : "Quick SSH login command (works in any terminal)"}
                              </div>
                              <code className="block truncate font-mono text-[11px] text-muted-foreground select-all">
                                {directLoginCmd}
                              </code>
                            </div>
                            <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                              {aliasLoginCmd && (
                                <Button
                                  variant="outline"
                                  size="xs"
                                  title={aliasLoginCmd}
                                  onClick={() =>
                                    void handleCopyCommand(`${k.id}:alias`, aliasLoginCmd)
                                  }
                                >
                                  {copiedCmdId === `${k.id}:alias` ? (
                                    <Check className="h-3 w-3 text-emerald-500" />
                                  ) : (
                                    <Terminal className="h-3 w-3" />
                                  )}
                                  {zh ? `复制 ${aliasLoginCmd}` : `Copy ${aliasLoginCmd}`}
                                </Button>
                              )}
                              <Button
                                variant="outline"
                                size="xs"
                                title={directLoginCmd}
                                onClick={() =>
                                  void handleCopyCommand(
                                    `${k.id}:direct`,
                                    directLoginCmd,
                                    !firstLinkedHost?.hostname?.trim(),
                                  )
                                }
                              >
                                {copiedCmdId === `${k.id}:direct` ? (
                                  <Check className="h-3 w-3 text-emerald-500" />
                                ) : (
                                  <Copy className="h-3 w-3" />
                                )}
                                {aliasLoginCmd
                                  ? zh
                                    ? "复制 -i 直连命令"
                                    : "Copy -i Cmd"
                                  : zh
                                    ? "复制登录命令"
                                    : "Copy Login Cmd"}
                              </Button>
                            </div>
                          </div>
                        )}
                        <div className="flex flex-wrap items-center justify-between gap-2 px-3 py-2">
                          <span className="text-[11px] text-muted-foreground">
                            {zh
                              ? "部署到服务器：将上方公钥粘进云厂商控制台（如 VPS 创建页），或写入目标机 ~/.ssh/authorized_keys"
                              : "Deploy to server: paste the public key into your cloud provider panel or append it to ~/.ssh/authorized_keys"}
                          </span>
                          {k.publicKeyText && (
                            <Button
                              variant="outline"
                              size="xs"
                              title={sshCopyIdCmd}
                              onClick={() =>
                                void handleCopyCommand(`${k.id}:copyid`, sshCopyIdCmd)
                              }
                            >
                              {copiedCmdId === `${k.id}:copyid` ? (
                                <Check className="h-3 w-3 text-emerald-500" />
                              ) : (
                                <Terminal className="h-3 w-3" />
                              )}
                              {zh ? "复制 ssh-copy-id 命令" : "Copy ssh-copy-id"}
                            </Button>
                          )}
                        </div>
                      </div>
                    ) : (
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
                    )}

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
          };

          if (groupedAllSections) {
            return (
              <div className="space-y-5">
                {groupedAllSections.map((section) => (
                  <section key={section.id} className="space-y-2.5">
                    <div className="flex items-center gap-2 px-0.5">
                      <h2 className="text-[11.5px] font-semibold uppercase tracking-[0.04em] text-muted-foreground">
                        {section.title}
                      </h2>
                      <span className="rounded-full bg-muted px-1.5 py-[1px] font-mono text-[10.5px] tabular-nums text-muted-foreground">
                        {section.items.length}
                      </span>
                    </div>
                    <div className="space-y-3">{section.items.map(renderKeyCard)}</div>
                  </section>
                ))}
              </div>
            );
          }

          return <div className="space-y-3">{filteredKeys.map(renderKeyCard)}</div>;
        })()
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

      {/* Import Existing SSH Private Key Modal */}
      <Modal
        open={importOpen}
        onClose={importing ? undefined : () => setImportOpen(false)}
        title={zh ? "导入已有 SSH 私钥" : "Import Existing SSH Key"}
        subtitle={
          zh
            ? "安全复制到 ~/.ssh/ 并自动设置 0600 权限，不改动源文件，私钥内容不经过前端"
            : "Safely copies into ~/.ssh/ with 0600 permissions without modifying the source file"
        }
        widthClass="max-w-md"
        footer={
          <>
            <span />
            <div className="flex items-center gap-2">
              <Button
                variant="outline"
                size="sm"
                disabled={importing}
                onClick={() => setImportOpen(false)}
              >
                {t.common.cancel}
              </Button>
              <Button
                size="sm"
                disabled={importing || isReadOnly || !importValidation.valid}
                onClick={() => void handleImportKey()}
              >
                <Upload className="h-3.5 w-3.5" />
                {importing ? t.common.loading : zh ? "导入到 ~/.ssh/" : "Import into ~/.ssh/"}
              </Button>
            </div>
          </>
        }
      >
        <div className="space-y-3.5 text-[12.5px]">
          <div>
            <label className="mb-1.5 block text-[12px] font-medium text-foreground/85">
              {zh ? "私钥文件" : "Private key file"}
            </label>
            <div className="flex items-center gap-2">
              <Input
                className="font-mono text-[12px]"
                value={importSourcePath}
                disabled={importing}
                placeholder={zh ? "例如 ~/Downloads/my-server.pem" : "e.g. ~/Downloads/my-server.pem"}
                onChange={(e) => {
                  const val = e.target.value;
                  setImportSourcePath(val);
                  if (importError) setImportError(null);
                  if (!importFilenameTouched) {
                    setImportFilename(val.trim() ? suggestImportedFilename(val) : "");
                  }
                  if (!importPurposeTouched && /\.(pem|key)$/i.test(val.trim())) {
                    setImportPurpose("ssh_host");
                  }
                }}
              />
              <Button
                variant="outline"
                size="sm"
                className="shrink-0"
                disabled={importing}
                onClick={() => void handlePickImportKeyFile()}
              >
                {zh ? "选择文件" : "Browse"}
              </Button>
            </div>
            {importValidation.sourceError ? (
              <p className="mt-1.5 text-[11.5px] text-red-600 dark:text-red-400">
                {importValidation.sourceError}
              </p>
            ) : (
              <p className="mt-1.5 text-[11px] text-muted-foreground">
                {zh
                  ? "支持无后缀 OpenSSH 私钥、.pem、.key。同目录若有同名 .pub 会一起带入；无 .pub 时会自动无损生成。"
                  : "Supports extensionless OpenSSH keys, .pem, and .key. Copies sibling .pub if present, or auto-generates it."}
              </p>
            )}
          </div>

          <div>
            <label className="mb-1.5 block text-[12px] font-medium text-foreground/85">
              {zh ? "保存到 ~/.ssh/ 的文件名" : "Filename in ~/.ssh/"}
            </label>
            <div className="flex items-center">
              <span className="inline-flex h-[30px] shrink-0 items-center rounded-l-[7px] border border-r-0 border-input bg-muted/60 px-2.5 font-mono text-[11.5px] text-muted-foreground">
                ~/.ssh/
              </span>
              <Input
                className="rounded-l-none font-mono text-[12px]"
                value={importFilename}
                disabled={importing}
                placeholder="id_ed25519_server"
                onChange={(e) => {
                  setImportFilename(e.target.value);
                  setImportFilenameTouched(true);
                  if (importError) setImportError(null);
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && !importing && importValidation.valid) {
                    void handleImportKey();
                  }
                }}
              />
            </div>
            {importValidation.nameError && (
              <p className="mt-1.5 text-[11.5px] text-red-600 dark:text-red-400">
                {importValidation.nameError}
              </p>
            )}
          </div>

          <div>
            <label className="mb-1.5 block text-[12px] font-medium text-foreground/85">
              {zh ? "用途分类" : "Key purpose"}
            </label>
            <SegmentedControl<KeyPurpose>
              size="sm"
              value={importPurpose}
              onChange={(v) => {
                setImportPurpose(v);
                setImportPurposeTouched(true);
              }}
              options={[
                { value: "git", label: zh ? "Git 平台账号" : "Git Profile" },
                { value: "ssh_host", label: zh ? "SSH 主机 / VPS" : "SSH Host / VPS" },
              ]}
            />
          </div>

          {importError && (
            <div className="rounded-lg border border-red-500/30 bg-red-500/10 px-3 py-2 text-[11.5px] text-red-700 dark:text-red-300">
              {importError}
            </div>
          )}
        </div>
      </Modal>

      {/* Restore Missing .pub Public Key Modal */}
      <Modal
        open={Boolean(restoreModal)}
        onClose={
          restoringModalBusy
            ? undefined
            : () => {
                setRestoreModal(null);
                setRestorePassphrase("");
                setRestoreError(null);
              }
        }
        title={
          restoreModal?.reason === "deleted_on_copy"
            ? zh
              ? "公钥文件不存在，是否重新生成？"
              : "Public Key File Missing — Restore?"
            : zh
              ? "恢复 SSH 公钥文件（.pub）"
              : "Restore SSH Public Key (.pub)"
        }
        subtitle={restoreModal ? `~/.ssh/${restoreModal.key.filename}.pub` : undefined}
        widthClass="max-w-md"
        footer={
          <>
            <span />
            <div className="flex items-center gap-2">
              <Button
                variant="outline"
                size="sm"
                disabled={restoringModalBusy}
                onClick={() => {
                  setRestoreModal(null);
                  setRestorePassphrase("");
                  setRestoreError(null);
                }}
              >
                {t.common.cancel}
              </Button>
              <Button
                size="sm"
                disabled={
                  restoringModalBusy ||
                  isReadOnly ||
                  Boolean(restoreModal?.needPassphrase && !restorePassphrase)
                }
                title={isReadOnly ? readOnlyTip : undefined}
                onClick={() => {
                  if (!restoreModal) return;
                  void runRestorePublicKey(restoreModal.key, {
                    passphrase: restoreModal.needPassphrase ? restorePassphrase : undefined,
                    comment: restoreComment,
                    fromModal: true,
                  });
                }}
              >
                <KeyRound className="h-3.5 w-3.5" />
                {restoringModalBusy
                  ? t.common.loading
                  : zh
                    ? "重新生成并复制"
                    : "Restore & Copy"}
              </Button>
            </div>
          </>
        }
      >
        {restoreModal && (
          <div className="space-y-3 text-[12.5px]">
            <div className="rounded-lg border border-sky-500/25 bg-sky-500/[0.06] px-3 py-2 text-[11.5px] leading-relaxed text-sky-900 dark:text-sky-200">
              {restoreModal.reason === "deleted_on_copy"
                ? zh
                  ? `未在磁盘找到 ~/.ssh/${restoreModal.key.filename}.pub（可能已被外部删除），但私钥文件仍完好。重新生成仅从私钥推导公钥，指纹完全不变，已上传到 GitHub / 服务器的公钥不会失效；若 .pub 已存在也不会覆盖原文件。`
                  : `~/.ssh/${restoreModal.key.filename}.pub was not found on disk, but the private key is intact. Restoring derives the identical public key & fingerprint without modifying the private key or overwriting any existing .pub.`
                : zh
                  ? `该私钥设置了密码短语，需要输入一次密码解锁后由原生 ssh-keygen 导出 ~/.ssh/${restoreModal.key.filename}.pub（密码仅用于本次解锁，不落盘、不记录日志；导出后指纹完全不变）。`
                  : `This private key is protected by a passphrase. Enter it once so native ssh-keygen can derive ~/.ssh/${restoreModal.key.filename}.pub (never stored or logged; fingerprint stays identical).`}
            </div>

            {restoreModal.needPassphrase && (
              <div>
                <label className="mb-1.5 block text-[12px] font-medium text-foreground/85">
                  {zh ? "私钥密码短语（Passphrase）" : "Private key passphrase"}
                </label>
                <Input
                  autoFocus
                  type="password"
                  value={restorePassphrase}
                  disabled={restoringModalBusy}
                  placeholder={zh ? "输入私钥密码短语" : "Enter passphrase"}
                  onChange={(e) => {
                    setRestorePassphrase(e.target.value);
                    if (restoreError) setRestoreError(null);
                  }}
                  onKeyDown={(e) => {
                    if (
                      e.key === "Enter" &&
                      !restoringModalBusy &&
                      !isReadOnly &&
                      restorePassphrase
                    ) {
                      void runRestorePublicKey(restoreModal.key, {
                        passphrase: restorePassphrase,
                        comment: restoreComment,
                        fromModal: true,
                      });
                    }
                  }}
                />
              </div>
            )}

            {restoreModal.needPassphrase && (
              <div>
                <label className="mb-1.5 block text-[12px] font-medium text-foreground/85">
                  {zh ? "公钥末尾备注（可选）" : "Public key comment (optional)"}
                </label>
                <Input
                  className="font-mono text-[12px]"
                  value={restoreComment}
                  disabled={restoringModalBusy}
                  placeholder={zh ? "留空则无备注，例如 you@example.com" : "Optional, e.g. you@example.com"}
                  onChange={(e) => setRestoreComment(e.target.value)}
                  onKeyDown={(e) => {
                    if (
                      e.key === "Enter" &&
                      !restoringModalBusy &&
                      !isReadOnly &&
                      restorePassphrase
                    ) {
                      void runRestorePublicKey(restoreModal.key, {
                        passphrase: restorePassphrase,
                        comment: restoreComment,
                        fromModal: true,
                      });
                    }
                  }}
                />
              </div>
            )}

            {restoreError && (
              <p className="text-[11.5px] text-red-600 dark:text-red-400">{restoreError}</p>
            )}
          </div>
        )}
      </Modal>

      {/* Rename SSH Key Modal */}
      <Modal
        open={Boolean(renameTarget)}
        onClose={renaming ? undefined : () => setRenameTarget(null)}
        title={zh ? "重命名 SSH 密钥" : "Rename SSH Key"}
        subtitle={renameTarget?.displayPath}
        widthClass="max-w-md"
        footer={
          <>
            <span />
            <div className="flex items-center gap-2">
              <Button
                variant="outline"
                size="sm"
                disabled={renaming}
                onClick={() => setRenameTarget(null)}
              >
                {t.common.cancel}
              </Button>
              <Button
                size="sm"
                disabled={renaming || !renameValidation.valid}
                onClick={() => void handleRename()}
              >
                <Pencil className="h-3.5 w-3.5" />
                {renaming ? t.common.loading : zh ? "确认重命名" : "Rename"}
              </Button>
            </div>
          </>
        }
      >
        {renameTarget && (
          <div className="space-y-3 text-[12.5px]">
            <div>
              <label className="mb-1.5 block text-[12px] font-medium text-foreground/85">
                {zh ? "新文件名" : "New filename"}
              </label>
              <div className="flex items-center">
                <span className="inline-flex h-[30px] shrink-0 items-center rounded-l-[7px] border border-r-0 border-input bg-muted/60 px-2.5 font-mono text-[11.5px] text-muted-foreground">
                  ~/.ssh/
                </span>
                <Input
                  autoFocus
                  className="rounded-l-none font-mono text-[12px]"
                  value={renameInput}
                  disabled={renaming}
                  placeholder={renameTarget.filename}
                  onChange={(e) => setRenameInput(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && !renaming && renameValidation.valid) {
                      void handleRename();
                    }
                  }}
                />
              </div>
              {renameValidation.error ? (
                <p className="mt-1.5 text-[11.5px] text-red-600 dark:text-red-400">
                  {renameValidation.error}
                </p>
              ) : (
                <p className="mt-1.5 text-[11px] text-muted-foreground">
                  {renameTarget.hasPrivateKey && renameTarget.publicKeyText
                    ? zh
                      ? `将同时重命名私钥与公钥（${renameTarget.filename} 与 ${renameTarget.filename}.pub），私钥权限保持不变。`
                      : `Renames both private and public key files (${renameTarget.filename} & .pub) while preserving permissions.`
                    : renameTarget.hasPrivateKey
                      ? zh
                        ? `将重命名私钥文件 ~/.ssh/${renameTarget.filename}，权限保持不变。`
                        : `Renames private key ~/.ssh/${renameTarget.filename} while preserving permissions.`
                      : zh
                        ? `将重命名公钥文件 ~/.ssh/${renameTarget.filename}.pub。`
                        : `Renames public key ~/.ssh/${renameTarget.filename}.pub.`}
                </p>
              )}
            </div>

            {(renameTarget.referencedBy.length > 0 || renameTarget.hostReferences.length > 0) && (
              <div className="rounded-lg border border-sky-500/25 bg-sky-500/[0.06] px-3 py-2 text-[11.5px] text-sky-900 dark:text-sky-200">
                {zh
                  ? `检测到已关联 ${[
                      renameTarget.referencedBy.length > 0
                        ? `${renameTarget.referencedBy.length} 个 Git 账号端点`
                        : "",
                      renameTarget.hostReferences.length > 0
                        ? `${renameTarget.hostReferences.length} 台 SSH 主机`
                        : "",
                    ]
                      .filter(Boolean)
                      .join("、")}：重命名后会自动同步更新 ~/.ssh/config 与绑定引用，并提前创建配置快照。`
                  : `Linked to ${[
                      renameTarget.referencedBy.length > 0
                        ? `${renameTarget.referencedBy.length} Git endpoint(s)`
                        : "",
                      renameTarget.hostReferences.length > 0
                        ? `${renameTarget.hostReferences.length} SSH host(s)`
                        : "",
                    ]
                      .filter(Boolean)
                      .join(" & ")}: SSHift will automatically update ~/.ssh/config and create a snapshot first.`}
              </div>
            )}

            {renameTarget.externalHostReferences.length > 0 && (
              <div className="flex items-start gap-2 rounded-lg border border-amber-500/35 bg-amber-500/10 p-2.5 text-[11.5px] text-amber-800 dark:text-amber-300">
                <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                <span>
                  {zh
                    ? `注意：此密钥还在 ~/.ssh/config 托管块外的手工 Host（${renameTarget.externalHostReferences.join(", ")}）中被引用，托管块外配置需你手动修改路径。`
                    : `Note: referenced by unmanaged ~/.ssh/config Host(s): ${renameTarget.externalHostReferences.join(", ")}. Update those manually.`}
                </span>
              </div>
            )}
          </div>
        )}
      </Modal>

      {/* Protected Delete Modal */}
      {(() => {
        const ci = health?.os !== "linux";
        const homeDir = health?.homeDir;
        const draftProfileRefSet = new Set(
          (deleteTarget?.referencedBy ?? []).map((r) => `${r.profileId}::${r.endpointId}`),
        );
        const draftHostRefSet = new Set(
          (deleteTarget?.hostReferences ?? []).map((h) => h.hostId),
        );
        const committedOnlyProfileRefs: Array<{
          profileId: string;
          profileName: string;
          profileColor: string;
          endpointId: string;
          endpointLabel: string;
        }> = [];
        const committedOnlyHostRefs: Array<{
          hostId: string;
          hostName: string;
          alias: string;
        }> = [];
        if (deleteTarget) {
          for (const p of committed.profiles) {
            for (const ep of p.endpoints) {
              if (
                keyRefMatchesKey(deleteTarget, ep.keyId, ep.keyPath, {
                  caseInsensitive: ci,
                  homeDir,
                }) &&
                !draftProfileRefSet.has(`${p.id}::${ep.id}`)
              ) {
                committedOnlyProfileRefs.push({
                  profileId: p.id,
                  profileName: p.name,
                  profileColor: p.color,
                  endpointId: ep.id,
                  endpointLabel: ep.hostname || ep.aliases[0] || ep.id,
                });
              }
            }
          }
          for (const h of committed.sshHosts ?? []) {
            if (
              keyRefMatchesKey(deleteTarget, h.keyId, h.keyPath, {
                caseInsensitive: ci,
                homeDir,
              }) &&
              !draftHostRefSet.has(h.id)
            ) {
              committedOnlyHostRefs.push({
                hostId: h.id,
                hostName: h.name || h.alias,
                alias: h.alias,
              });
            }
          }
        }
        const hasDraftRefs = Boolean(
          deleteTarget &&
            (deleteTarget.referencedBy.length > 0 || deleteTarget.hostReferences.length > 0),
        );
        const hasCommittedOnlyRefs =
          committedOnlyProfileRefs.length > 0 || committedOnlyHostRefs.length > 0;
        const hasExternalRefs = Boolean(
          deleteTarget && deleteTarget.externalHostReferences.length > 0,
        );
        const deleteBlocked = hasDraftRefs || hasCommittedOnlyRefs || hasExternalRefs;

        return (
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
              {deleteTarget && !deleteBlocked && (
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
        {deleteTarget && deleteBlocked ? (
          <div className="space-y-3 text-[12.5px]">
            {hasDraftRefs && (
              <>
                <div className="flex items-start gap-2 rounded-lg border border-amber-500/35 bg-amber-500/10 p-3 text-amber-800 dark:text-amber-300">
                  <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
                  <span>
                    {deleteTarget.hostReferences.length > 0 && deleteTarget.referencedBy.length === 0
                      ? zh
                        ? "该密钥正被以下 SSH 主机绑定，请先解除绑定或轮换密钥后再删除。"
                        : "This key is currently used by the SSH host(s) below. Unlink or rotate it before deleting."
                      : deleteTarget.hostReferences.length > 0
                        ? zh
                          ? "该密钥正被以下 Git 账号与 SSH 主机引用，请先解除引用或轮换密钥后再删除。"
                          : "This key is referenced by both Git profile(s) and SSH host(s) below. Unlink or rotate it first."
                        : t.keys.deleteInUse}
                  </span>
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
                              <span className="font-medium truncate max-w-[140px]">
                                {ref.profileName}
                              </span>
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
                            <span className="font-medium truncate max-w-[140px]">
                              {ref.profileName}
                            </span>
                            <span className="font-mono text-[11px] text-muted-foreground truncate min-w-0">
                              ({ref.endpointLabel})
                            </span>
                          </div>
                        )}
                      </li>
                    );
                  })}
                  {deleteTarget.hostReferences.map((href) => (
                    <li key={`host-${href.hostId}`}>
                      <button
                        type="button"
                        onClick={() => {
                          setDeleteTarget(null);
                          openSshHostsDrawer({ focusHostId: href.hostId });
                        }}
                        title={zh ? "打开 SSH 主机面板解除绑定" : "Open SSH Hosts to unlink"}
                        className="flex w-full items-center justify-between gap-2 min-w-0 rounded-md border border-sky-500/25 bg-sky-500/[0.06] px-2.5 py-1.5 text-left text-[12px] hover:border-sky-500/45 hover:bg-sky-500/[0.12] cursor-pointer transition-colors"
                      >
                        <span className="flex items-center gap-2 min-w-0">
                          <Server className="h-3.5 w-3.5 shrink-0 text-sky-600 dark:text-sky-400" />
                          <span className="font-medium truncate max-w-[140px]">
                            {href.hostName}
                          </span>
                          <span className="font-mono text-[11px] text-muted-foreground truncate min-w-0">
                            (ssh {href.alias})
                          </span>
                        </span>
                        <ChevronRight className="h-3.5 w-3.5 shrink-0 text-muted-foreground/60" />
                      </button>
                    </li>
                  ))}
                </ul>
              </>
            )}

            {hasCommittedOnlyRefs && (
              <div className="space-y-2">
                <div className="flex items-start gap-2 rounded-lg border border-amber-500/35 bg-amber-500/10 p-3 text-amber-800 dark:text-amber-300">
                  <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
                  <span>
                    {zh
                      ? "磁盘上已生效的配置仍在引用该密钥（你已在草稿中解除引用）。请先点击顶部「待应用」写入变更后再删除此密钥。"
                      : "The applied configuration on disk still references this key (already unlinked in your draft). Apply your pending draft changes first before deleting this key."}
                  </span>
                </div>
                <ul className="max-h-36 space-y-1.5 overflow-y-auto pl-1 pr-1">
                  {committedOnlyProfileRefs.map((ref) => (
                    <li
                      key={`committed-${ref.profileId}-${ref.endpointId}`}
                      className="flex items-center gap-2 min-w-0 rounded-md border border-border bg-muted/40 px-2.5 py-1.5 text-[12px]"
                    >
                      <span
                        className="h-2.5 w-2.5 shrink-0 rounded-full"
                        style={{ backgroundColor: ref.profileColor }}
                      />
                      <span className="font-medium truncate max-w-[140px]">{ref.profileName}</span>
                      <span className="font-mono text-[11px] text-muted-foreground truncate min-w-0">
                        ({ref.endpointLabel})
                      </span>
                    </li>
                  ))}
                  {committedOnlyHostRefs.map((href) => (
                    <li
                      key={`committed-host-${href.hostId}`}
                      className="flex items-center gap-2 min-w-0 rounded-md border border-sky-500/25 bg-sky-500/[0.06] px-2.5 py-1.5 text-[12px]"
                    >
                      <Server className="h-3.5 w-3.5 shrink-0 text-sky-600 dark:text-sky-400" />
                      <span className="font-medium truncate max-w-[140px]">{href.hostName}</span>
                      <span className="font-mono text-[11px] text-muted-foreground truncate min-w-0">
                        (ssh {href.alias})
                      </span>
                    </li>
                  ))}
                </ul>
              </div>
            )}

            {hasExternalRefs && (
              <div className="flex items-start gap-2 rounded-lg border border-amber-500/35 bg-amber-500/10 p-3 text-amber-800 dark:text-amber-300">
                <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
                <span>
                  {zh
                    ? `此密钥正被 ~/.ssh/config 托管块外的手工 Host（${deleteTarget.externalHostReferences.join(", ")}）引用，请先在外部 ~/.ssh/config 中移除引用后再删除。`
                    : `This key is referenced by unmanaged ~/.ssh/config Host(s) (${deleteTarget.externalHostReferences.join(", ")}). Remove those external references before deleting this key.`}
                </span>
              </div>
            )}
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
        );
      })()}
    </div>
  );
}
