import { useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Copy,
  ExternalLink,
  FolderOpen,
  KeyRound,
  Upload,
  XCircle,
} from "lucide-react";
import { Badge, Button, InfoTip, Input, Label, Modal, Select } from "@/components/ui";
import { api } from "@/lib/ipc";
import {
  buildSshCommandPreview,
  cn,
  copyToClipboard,
  matchesEndpointInsteadOf,
  openExternalUrl,
  parseBackendError,
  pickDirectory,
  quotePosixShellArg,
} from "@/lib/utils";
import { countDraftChanges, useAppStore, useI18n } from "@/stores/appStore";
import type {
  CloneUrlPreview,
  LocalDirStatus,
  PlatformKind,
  Profile,
  PublishRepoResult,
  SshEndpoint,
} from "@/types/models";

interface PublishRepoModalProps {
  open: boolean;
  onClose: () => void;
}

function newRepoUrlForPlatform(platform: PlatformKind | undefined, hostname: string | undefined): {
  label: string;
  url: string;
} | null {
  const host = hostname?.trim();
  if (platform === "github" || host?.toLowerCase() === "github.com") {
    return { label: "GitHub", url: "https://github.com/new" };
  }
  if (platform === "gitlab" || host?.toLowerCase() === "gitlab.com") {
    const base = host && host.toLowerCase() !== "gitlab.com" ? `https://${host}` : "https://gitlab.com";
    return { label: "GitLab", url: `${base}/projects/new` };
  }
  if (platform === "gitee" || host?.toLowerCase() === "gitee.com") {
    return { label: "Gitee", url: "https://gitee.com/projects/new" };
  }
  if (platform === "bitbucket" || host?.toLowerCase() === "bitbucket.org") {
    return { label: "Bitbucket", url: "https://bitbucket.org/repo/create" };
  }
  return null;
}

function computeDefaultKeepOriginalUrl(
  profile: Profile | undefined,
  ep: SshEndpoint | undefined,
  rawUrl = "",
): boolean {
  return Boolean(
    profile?.routeStrategy === "ssh_command" ||
      ep?.isDefaultHost ||
      matchesEndpointInsteadOf(rawUrl, profile, ep),
  );
}

function keyBasename(path: string): string {
  const norm = path.trim().replace(/\\/g, "/");
  const parts = norm.split("/");
  return parts[parts.length - 1] || norm;
}

export function PublishRepoModal({ open, onClose }: PublishRepoModalProps) {
  const { zh, t } = useI18n();
  const committed = useAppStore((s) => s.committedConfig);
  const draft = useAppStore((s) => s.draftConfig);
  const settings = useAppStore((s) => s.settings);
  const health = useAppStore((s) => s.health);
  const saveSettings = useAppStore((s) => s.saveSettings);
  const scanRepos = useAppStore((s) => s.scanRepos);
  const addToast = useAppStore((s) => s.addToast);

  const isReadOnly = committed.protectionMode === "read_only";
  const hasPendingDraft = useMemo(
    () => countDraftChanges(committed, draft) > 0,
    [committed, draft],
  );
  const profiles = useMemo(() => {
    const enabled = committed.profiles.filter((p) => p.enabled);
    return enabled.length > 0 ? enabled : committed.profiles;
  }, [committed.profiles]);

  const [dirPath, setDirPath] = useState("");
  const [dirStatus, setDirStatus] = useState<LocalDirStatus | null>(null);
  const [inspectingDir, setInspectingDir] = useState(false);

  const [rawUrl, setRawUrl] = useState("");
  const [profileId, setProfileId] = useState("");
  const [profileManual, setProfileManual] = useState(false);
  const [endpointId, setEndpointId] = useState("");
  const [preferredAlias, setPreferredAlias] = useState("");
  const [aliasManual, setAliasManual] = useState(false);
  const [keepOriginalUrl, setKeepOriginalUrl] = useState(false);
  const [preview, setPreview] = useState<CloneUrlPreview | null>(null);
  const [previewing, setPreviewing] = useState(false);

  const [branch, setBranch] = useState("main");
  const [branchManual, setBranchManual] = useState(false);
  const [commitMessage, setCommitMessage] = useState("feat: initial commit");
  const [createCommit, setCreateCommit] = useState(true);
  const [bindOnly, setBindOnly] = useState(false);
  const [replaceOrigin, setReplaceOrigin] = useState(false);
  const [writeLocalFallback, setWriteLocalFallback] = useState(false);
  const [advancedOpen, setAdvancedOpen] = useState(false);

  const [copiedCmd, setCopiedCmd] = useState(false);
  const [running, setRunning] = useState(false);
  const [percent, setPercent] = useState(0);
  const [logs, setLogs] = useState<string[]>([]);
  const [result, setResult] = useState<PublishRepoResult | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [addingRoot, setAddingRoot] = useState(false);

  const dirSeqRef = useRef(0);
  const previewSeqRef = useRef(0);
  const copyTimerRef = useRef<number | null>(null);
  const branchManualRef = useRef(branchManual);
  branchManualRef.current = branchManual;
  const rawUrlRef = useRef(rawUrl);
  rawUrlRef.current = rawUrl;
  const profileManualRef = useRef(profileManual);
  profileManualRef.current = profileManual;
  const profilesRef = useRef(profiles);
  profilesRef.current = profiles;
  const logRef = useRef<HTMLPreElement | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const selectedProfile = profiles.find((p) => p.id === profileId) ?? profiles[0];
  const selectedEp =
    selectedProfile?.endpoints.find((e) => e.id === endpointId) ??
    selectedProfile?.endpoints[0];

  const aliasOptions = useMemo(() => {
    if (!selectedEp) return [];
    const list: string[] = [];
    for (const a of selectedEp.aliases) {
      const clean = a.trim();
      if (clean && !list.includes(clean)) list.push(clean);
    }
    const hn = selectedEp.hostname.trim();
    if (hn && !list.includes(hn)) list.push(hn);
    return list;
  }, [selectedEp]);

  const distinctAlias = useMemo(() => {
    if (!selectedEp) return null;
    const hn = selectedEp.hostname.trim().toLowerCase();
    return (
      selectedEp.aliases
        .map((a) => a.trim())
        .find((a) => a.length > 0 && a.toLowerCase() !== hn) ?? null
    );
  }, [selectedEp]);

  const matchesAutoRewriteForUrl = useMemo(
    () => matchesEndpointInsteadOf(rawUrl, selectedProfile, selectedEp),
    [rawUrl, selectedProfile, selectedEp],
  );

  useEffect(() => {
    if (!open) {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
        copyTimerRef.current = null;
      }
      return;
    }
    dirSeqRef.current++;
    previewSeqRef.current++;
    setDirPath("");
    setDirStatus(null);
    setInspectingDir(false);
    setRawUrl("");
    setProfileManual(false);
    setAliasManual(false);
    setKeepOriginalUrl(false);
    setPreview(null);
    setPreviewing(false);
    setBranch("main");
    setBranchManual(false);
    setCommitMessage("feat: initial commit");
    setCreateCommit(true);
    setBindOnly(false);
    setReplaceOrigin(false);
    setWriteLocalFallback(false);
    setAdvancedOpen(false);
    setCopiedCmd(false);
    setRunning(false);
    setPercent(0);
    setLogs([]);
    setResult(null);
    setErrorMsg(null);
    const first = profiles[0];
    setProfileId(first?.id ?? "");
    const ep = first?.endpoints[0];
    setEndpointId(ep?.id ?? "");
    const preferOrig = computeDefaultKeepOriginalUrl(first, ep, "");
    setKeepOriginalUrl(preferOrig);
    setPreferredAlias(
      preferOrig
        ? ep?.hostname.trim() || ""
        : ep?.aliases.find((a) => a.trim())?.trim() || ep?.hostname.trim() || "",
    );
  }, [open]);

  // Keep SSH entry choice aligned with whether the current URL actually matches an insteadOf rewrite
  useEffect(() => {
    if (!open || aliasManual || !selectedProfile || !selectedEp) return;
    const preferOrig = computeDefaultKeepOriginalUrl(selectedProfile, selectedEp, rawUrl);
    setKeepOriginalUrl(preferOrig);
    setPreferredAlias(
      preferOrig
        ? selectedEp.hostname.trim() || ""
        : selectedEp.aliases.find((a) => a.trim())?.trim() || selectedEp.hostname.trim() || "",
    );
  }, [open, aliasManual, selectedProfile, selectedEp, rawUrl]);

  // Listen to backend `publish-progress` events
  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    void api
      .onPublishProgress((ev) => {
        if (cancelled) return;
        setLogs((prev) => [...prev.slice(-100), ev.line]);
        if (ev.percent !== null && ev.percent !== undefined) {
          setPercent(ev.percent);
        }
      })
      .then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [open]);

  useEffect(() => {
    if (logRef.current) {
      logRef.current.scrollTop = logRef.current.scrollHeight;
    }
  }, [logs]);

  // Debounced local directory inspection
  useEffect(() => {
    const trimmed = dirPath.trim();
    if (!open || !trimmed) {
      dirSeqRef.current++;
      setDirStatus(null);
      setInspectingDir(false);
      return;
    }
    const seq = ++dirSeqRef.current;
    setInspectingDir(true);
    const timer = window.setTimeout(() => {
      void api
        .inspectLocalDirForPublish(trimmed)
        .then((st) => {
          if (seq !== dirSeqRef.current) return;
          setDirStatus(st);
          setReplaceOrigin(false);
          if (!branchManualRef.current && st.currentBranch) {
            setBranch(st.currentBranch);
          }
          if (!rawUrlRef.current.trim() && st.originUrl) {
            const detectedOrigin = st.originUrl;
            setRawUrl((curr) => (curr.trim() ? curr : detectedOrigin));
          }
        })
        .catch(() => {
          if (seq === dirSeqRef.current) setDirStatus(null);
        })
        .finally(() => {
          if (seq === dirSeqRef.current) setInspectingDir(false);
        });
    }, 160);
    return () => {
      dirSeqRef.current++;
      window.clearTimeout(timer);
    };
  }, [open, dirPath]);

  const manualProfileId = profileManual ? selectedProfile?.id : undefined;
  const manualEndpointId = profileManual ? selectedEp?.id : undefined;
  const manualPreferredAlias = profileManual ? preferredAlias : undefined;

  // Debounced remote URL analysis reusing `previewSmartClone`
  useEffect(() => {
    const trimmed = rawUrl.trim();
    if (!open || !trimmed) {
      previewSeqRef.current++;
      setPreview(null);
      setPreviewing(false);
      return;
    }
    const seq = ++previewSeqRef.current;
    setPreviewing(true);
    const timer = window.setTimeout(() => {
      void api
        .previewSmartClone({
          rawUrl: trimmed,
          profileId: manualProfileId,
          endpointId: manualEndpointId,
          preferredAlias: manualPreferredAlias,
          preferSshScheme: false,
          draftConfig: committed,
        })
        .then((pv) => {
          if (seq !== previewSeqRef.current) return;
          setPreview(pv);
          if (!profileManualRef.current && pv.suggestedProfileId) {
            const matched = profilesRef.current.find((p) => p.id === pv.suggestedProfileId);
            if (matched) {
              setProfileId(matched.id);
              const matchedEp =
                matched.endpoints.find((e) => {
                  const orig = pv.originalHost?.toLowerCase();
                  if (!orig) return false;
                  return (
                    e.hostname.toLowerCase() === orig ||
                    e.aliases.some((a) => a.toLowerCase() === orig)
                  );
                }) ?? matched.endpoints[0];
              if (matchedEp) {
                setEndpointId(matchedEp.id);
                const autoKeep = computeDefaultKeepOriginalUrl(matched, matchedEp, trimmed);
                const autoAlias = autoKeep
                  ? matchedEp.hostname.trim()
                  : matchedEp.aliases.find((a) => a.trim())?.trim() || matchedEp.hostname.trim();
                setPreferredAlias(autoAlias);
                setKeepOriginalUrl(autoKeep);
              }
            }
          }
        })
        .catch(() => {
          if (seq === previewSeqRef.current) setPreview(null);
        })
        .finally(() => {
          if (seq === previewSeqRef.current) setPreviewing(false);
        });
    }, 130);
    return () => {
      previewSeqRef.current++;
      window.clearTimeout(timer);
    };
  }, [open, rawUrl, manualProfileId, manualEndpointId, manualPreferredAlias, committed]);

  const previewFresh = Boolean(
    !previewing && preview && preview.rawUrl.trim() === rawUrl.trim(),
  );
  const isHttpRemote = /^https?:\/\//i.test(rawUrl.trim());
  const finalRemoteUrl = useMemo(() => {
    const trimmed = rawUrl.trim();
    if (!trimmed) return "";
    if (isHttpRemote || keepOriginalUrl || selectedProfile?.routeStrategy === "ssh_command") {
      return trimmed;
    }
    return previewFresh && preview?.rewrittenUrl?.trim() ? preview.rewrittenUrl.trim() : trimmed;
  }, [
    rawUrl,
    isHttpRemote,
    keepOriginalUrl,
    selectedProfile?.routeStrategy,
    previewFresh,
    preview?.rewrittenUrl,
  ]);

  const usingDistinctAlias = useMemo(() => {
    if (!selectedEp || !finalRemoteUrl || isHttpRemote) return false;
    const hostMatch =
      finalRemoteUrl.match(/^[a-z]+:\/\/(?:[^@/]+@)?([^/:]+)/i) ??
      finalRemoteUrl.match(/^[^@]+@([^:]+):/);
    const host = hostMatch?.[1]?.toLowerCase();
    if (!host) return false;
    return (
      host !== selectedEp.hostname.trim().toLowerCase() &&
      selectedEp.aliases.some((a) => a.trim().toLowerCase() === host)
    );
  }, [selectedEp, finalRemoteUrl, isHttpRemote]);

  // Request backend `core.sshCommand` on push whenever SSH would otherwise fall onto another account's default host key
  const useSshCommand = useMemo(() => {
    if (isHttpRemote || !selectedProfile || !selectedEp?.keyPath.trim()) return false;
    if (selectedProfile.routeStrategy === "ssh_command") return true;
    if (!usingDistinctAlias && !selectedEp.isDefaultHost && !matchesAutoRewriteForUrl) return true;
    return false;
  }, [isHttpRemote, selectedProfile, selectedEp, usingDistinctAlias, matchesAutoRewriteForUrl]);

  const sshCommandPreview = useMemo(() => {
    if (!useSshCommand || !selectedEp?.keyPath.trim()) return null;
    return buildSshCommandPreview(selectedEp.keyPath, selectedEp.port);
  }, [useSshCommand, selectedEp]);

  const originDiffers = Boolean(
    dirStatus?.hasOrigin &&
      dirStatus.originUrl &&
      finalRemoteUrl &&
      dirStatus.originUrl.trim() !== finalRemoteUrl.trim(),
  );

  const willCommit = Boolean(
    !bindOnly &&
      (!dirStatus?.isGitRepo ||
        !dirStatus.hasCommits ||
        (createCommit && dirStatus.hasUncommittedChanges)),
  );

  const commandPreview = useMemo(() => {
    const dir = dirPath.trim() || "/path/to/project";
    const url = finalRemoteUrl || "git@github.com:alice/my-project.git";
    const br = branch.trim() || "main";
    const msg = commitMessage.trim() || "feat: initial commit";
    const lines = [`cd ${quotePosixShellArg(dir)}`];
    if (!dirStatus?.isGitRepo) {
      lines.push(`git init -b ${quotePosixShellArg(br)}`);
    }
    if (dirStatus?.hasOrigin) {
      if (originDiffers) lines.push(`git remote set-url origin ${quotePosixShellArg(url)}`);
    } else {
      lines.push(`git remote add origin ${quotePosixShellArg(url)}`);
    }
    if (!bindOnly) {
      if (willCommit) {
        lines.push("git add -A");
        lines.push(`git commit -m ${quotePosixShellArg(msg)}`);
      }
      if (sshCommandPreview) {
        lines.push(
          `git -c ${quotePosixShellArg(`core.sshCommand=${sshCommandPreview}`)} push -u origin ${quotePosixShellArg(br)}`,
        );
      } else {
        lines.push(`git push -u origin ${quotePosixShellArg(br)}`);
      }
    }
    return lines.join("\n");
  }, [dirPath, finalRemoteUrl, branch, commitMessage, dirStatus, originDiffers, bindOnly, willCommit, sshCommandPreview]);

  const canSubmit = Boolean(
    !isReadOnly &&
      !running &&
      !inspectingDir &&
      dirStatus?.isDir &&
      previewFresh &&
      preview?.valid &&
      finalRemoteUrl &&
      selectedProfile &&
      branch.trim() &&
      (!originDiffers || replaceOrigin) &&
      (!willCommit || commitMessage.trim()),
  );

  const publishDisabledReason = isReadOnly
    ? zh
      ? "只读模式 · 仅可预览与复制命令"
      : "Read-only · preview & copy only"
    : !dirPath.trim()
      ? zh
        ? "请先选择本地项目文件夹"
        : "Choose a local project folder first"
      : inspectingDir
        ? zh
          ? "正在检查本地目录..."
          : "Inspecting local directory..."
        : !dirStatus?.isDir
          ? zh
            ? "请选择有效的本地文件夹"
            : "Select an existing folder"
          : !rawUrl.trim()
            ? zh
              ? "请填写空仓库远程地址"
              : "Enter the empty remote URL"
            : previewing
              ? zh
                ? "正在解析远程地址..."
                : "Validating remote URL..."
              : !previewFresh || !preview?.valid
                ? t.clone.invalidUrl
                : originDiffers && !replaceOrigin
                  ? zh
                    ? "请先勾选「替换已有 origin」"
                    : "Check 'Replace existing origin' to continue"
                  : !branch.trim()
                    ? zh
                      ? "请填写分支名"
                      : "Enter a branch name"
                    : willCommit && !commitMessage.trim()
                      ? zh
                        ? "请填写提交说明"
                        : "Enter a commit message"
                      : undefined;

  const newRepoLink = newRepoUrlForPlatform(selectedEp?.platform, selectedEp?.hostname);

  const parentDirOfResult = useMemo(() => {
    if (!result) return null;
    const norm = result.dirPath.replace(/\\/g, "/").replace(/\/+$/, "");
    const idx = norm.lastIndexOf("/");
    return idx > 0 ? norm.slice(0, idx) : null;
  }, [result]);

  const resultInsideScanRoots = useMemo(() => {
    if (!result) return true;
    const norm = (p: string) => {
      let s = p.trim().replace(/\\/g, "/").replace(/\/+$/, "");
      if (health?.homeDir && s.startsWith("~/")) {
        s = `${health.homeDir.replace(/\\/g, "/").replace(/\/+$/, "")}/${s.slice(2)}`;
      }
      return s.toLowerCase();
    };
    const target = norm(result.dirPath);
    return settings.scanRoots.some((r) => {
      const root = norm(r);
      return target === root || target.startsWith(`${root}/`);
    });
  }, [result, settings.scanRoots, health?.homeDir]);

  const handlePickFolder = async () => {
    try {
      const picked = await pickDirectory(
        zh ? "选择要关联或推送的本地项目目录" : "Select local project folder",
      );
      if (picked) {
        setDirPath(picked);
        setBranchManual(false);
        setResult(null);
        setErrorMsg(null);
      }
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    }
  };

  const handleSubmit = async () => {
    if (!canSubmit || !selectedProfile) return;
    setRunning(true);
    setPercent(5);
    setLogs([]);
    setResult(null);
    setErrorMsg(null);
    try {
      const res = await api.runPublishRepo({
        dirPath: dirPath.trim(),
        remoteUrl: finalRemoteUrl,
        profileId: selectedProfile.id,
        endpointId: selectedEp?.id ?? null,
        branch: branch.trim(),
        commitMessage: commitMessage.trim(),
        bindOnly,
        createCommit,
        replaceOrigin,
        writeLocalIdentityIfUnmatched: writeLocalFallback,
        useSshCommand,
      });
      setResult(res);
      setPercent(100);
      addToast(
        "success",
        res.pushed
          ? zh
            ? `已推送到 origin/${res.branch}`
            : `Pushed to origin/${res.branch}`
          : zh
            ? "已完成初始化并绑定远程仓库"
            : "Initialized and bound remote origin",
      );
      if (settings.scanRoots.length > 0) {
        void scanRepos();
      }
    } catch (err) {
      const msg = parseBackendError(err).message;
      setErrorMsg(msg);
      if (msg.includes("Effective Git identity")) {
        setAdvancedOpen(true);
      }
    } finally {
      setRunning(false);
    }
  };

  const handleAddParentToRoots = async () => {
    if (!parentDirOfResult || addingRoot) return;
    setAddingRoot(true);
    try {
      const nextRoots = [...settings.scanRoots, parentDirOfResult];
      const ok = await saveSettings({ scanRoots: nextRoots }, { silentToast: true });
      if (!ok) return;
      void scanRepos({ roots: nextRoots });
      addToast(
        "success",
        zh ? "已添加到扫描目录并开始刷新" : "Added to scan roots and refreshing",
      );
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    } finally {
      setAddingRoot(false);
    }
  };

  return (
    <Modal
      open={open}
      onClose={running ? undefined : onClose}
      title={zh ? "推送本地项目" : "Publish Local Project"}
      subtitle={
        zh
          ? "将本地目录关联到远程空仓库并完成推送"
          : "Connect a local folder to an empty remote repo and push"
      }
      widthClass="max-w-xl"
      footer={
        <>
          <span
            className="text-[11px] text-muted-foreground truncate max-w-[260px]"
            title={!result && !canSubmit ? publishDisabledReason : undefined}
          >
            {!result && !canSubmit && publishDisabledReason
              ? publishDisabledReason
              : zh
                ? "提交前自动核对署名邮箱"
                : "Author email verified before commit"}
          </span>
          <div className="flex items-center gap-2 shrink-0">
            <Button variant="outline" size="sm" disabled={running} onClick={onClose}>
              {result ? t.common.close : t.common.cancel}
            </Button>
            {!result && (
              <Button
                size="sm"
                disabled={!canSubmit}
                title={publishDisabledReason}
                onClick={() => void handleSubmit()}
              >
                <Upload className="h-3.5 w-3.5" />
                {running
                  ? zh
                    ? "执行中..."
                    : "Publishing..."
                  : bindOnly
                    ? zh
                      ? "仅初始化并绑定"
                      : "Init & Bind Only"
                    : zh
                      ? "一键提交并推送"
                      : "Commit & Push"}
              </Button>
            )}
          </div>
        </>
      }
    >
      <div className="space-y-4 text-[12px]">
        {/* Step 1: Local Directory */}
        <div className="space-y-1.5">
          <Label>{zh ? "1. 选择本地项目文件夹" : "1. Local project folder"}</Label>
          <div className="flex gap-2">
            <Input
              className="flex-1 font-mono text-[12px]"
              value={dirPath}
              disabled={running}
              onChange={(e) => {
                setDirPath(e.target.value);
                setResult(null);
                setErrorMsg(null);
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter" && canSubmit && !result) {
                  e.preventDefault();
                  void handleSubmit();
                }
              }}
              placeholder={zh ? "/Users/you/Projects/my-project" : "~/Projects/my-project"}
            />
            <Button variant="outline" disabled={running} onClick={() => void handlePickFolder()}>
              <FolderOpen className="h-3.5 w-3.5" />
              {zh ? "选择" : "Browse"}
            </Button>
          </div>
          {dirPath.trim() && !inspectingDir && dirStatus && (
            <div className="space-y-2 pt-0.5">
              {!dirStatus.isDir ? (
                <p className="text-[11px] text-red-600 dark:text-red-400">
                  {zh ? "该路径不存在或不是文件夹，请重新选择。" : "Directory does not exist."}
                </p>
              ) : (
                <>
                  <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
                    <Badge variant={dirStatus.isGitRepo ? "info" : "outline"}>
                      {dirStatus.isGitRepo
                        ? zh
                          ? `已有 Git · ${dirStatus.currentBranch || "未命名分支"}`
                          : `Git repo · ${dirStatus.currentBranch || "HEAD"}`
                        : zh
                          ? "未初始化（将自动 git init）"
                          : "Not initialized (will run git init)"}
                    </Badge>
                    {dirStatus.isGitRepo && (
                      <Badge variant="outline">
                        {dirStatus.hasCommits
                          ? dirStatus.hasUncommittedChanges
                            ? zh
                              ? "已有提交 · 有未提交改动"
                              : "Has commits · uncommitted changes"
                            : zh
                              ? "已有提交 · 工作区干净"
                              : "Has commits · clean tree"
                          : zh
                            ? "尚无提交记录"
                            : "No commits yet"}
                      </Badge>
                    )}
                    <Badge variant={dirStatus.hasGitignore ? "success" : "warning"}>
                      {dirStatus.hasGitignore
                        ? ".gitignore ✓"
                        : zh
                          ? "无 .gitignore"
                          : "No .gitignore"}
                    </Badge>
                  </div>
                  {dirStatus.hasHeavyUnignoredDir && (
                    <div className="flex items-start gap-2 rounded-[8px] border border-amber-500/35 bg-amber-500/10 px-3 py-2 text-[11px] text-amber-800 dark:text-amber-300">
                      <AlertTriangle className="h-3.5 w-3.5 shrink-0 mt-0.5" />
                      <span>
                        {zh
                          ? "目录缺少 .gitignore，且包含 node_modules / target / dist 等大文件夹，建议先补充 .gitignore 再推送。"
                          : "Missing .gitignore while large directories (e.g. node_modules, target, dist) exist. Add a .gitignore before pushing."}
                      </span>
                    </div>
                  )}
                </>
              )}
            </div>
          )}
        </div>

        {/* 2. Target Account */}
        <div className="space-y-1.5">
          {hasPendingDraft && (
            <div className="flex items-start gap-2 rounded-[8px] border border-amber-500/35 bg-amber-500/10 px-3 py-2 text-[11px] text-amber-800 dark:text-amber-300">
              <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
              <span>
                {zh
                  ? "推送使用已应用到磁盘的账号与 SSH 配置；你有未应用的草稿变更，如需使用新草稿账号请先点击顶部「待应用」写入。"
                  : "Publish uses applied profiles & SSH config on disk. Apply your pending draft changes first if you need newly staged profiles."}
              </span>
            </div>
          )}
          <div className="flex items-center justify-between gap-2">
            <Label>{zh ? "2. 选择目标账号档案" : "2. Target profile"}</Label>
            {preview?.suggestedProfileId === selectedProfile?.id && !profileManual && (
              <Badge variant="success" className="text-[9.5px]">
                {zh ? "已自动匹配" : "Auto-matched"}
              </Badge>
            )}
          </div>
          <Select
            value={selectedProfile?.id ?? ""}
            disabled={running || profiles.length === 0}
            onChange={(e) => {
              const next = profiles.find((p) => p.id === e.target.value);
              setProfileManual(true);
              setAliasManual(false);
              setProfileId(e.target.value);
              const ep = next?.endpoints[0];
              setEndpointId(ep?.id ?? "");
              const preferOrig = computeDefaultKeepOriginalUrl(next, ep, rawUrl);
              setKeepOriginalUrl(preferOrig);
              setPreferredAlias(
                preferOrig
                  ? ep?.hostname.trim() || ""
                  : ep?.aliases.find((a) => a.trim())?.trim() || ep?.hostname.trim() || "",
              );
            }}
          >
            {profiles.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </Select>
          {selectedProfile && selectedProfile.endpoints.length > 1 && (
            <div className="space-y-1 pt-0.5">
              <Label className="text-[11.5px]">{t.repos.targetEndpoint}</Label>
              <Select
                className="font-mono"
                value={selectedEp?.id ?? ""}
                disabled={running}
                onChange={(e) => {
                  const ep = selectedProfile.endpoints.find((x) => x.id === e.target.value);
                  setProfileManual(true);
                  setAliasManual(false);
                  setEndpointId(e.target.value);
                  const preferOrig = computeDefaultKeepOriginalUrl(selectedProfile, ep, rawUrl);
                  setKeepOriginalUrl(preferOrig);
                  setPreferredAlias(
                    preferOrig
                      ? ep?.hostname.trim() || ""
                      : ep?.aliases.find((a) => a.trim())?.trim() || ep?.hostname.trim() || "",
                  );
                }}
              >
                {selectedProfile.endpoints.map((ep) => (
                  <option key={ep.id} value={ep.id}>
                    {ep.hostname}
                    {ep.port !== 22 ? `:${ep.port}` : ""}
                  </option>
                ))}
              </Select>
            </div>
          )}
          {selectedProfile && selectedEp && (
            <div className="flex flex-wrap items-center gap-x-2.5 gap-y-0.5 text-[11px] text-muted-foreground px-0.5">
              <span className="inline-flex items-center gap-1.5">
                <span
                  className="h-2 w-2 rounded-full shrink-0"
                  style={{ backgroundColor: selectedProfile.color }}
                />
                <span>{selectedProfile.gitUserName}</span>
              </span>
              <span className="font-mono text-[10.5px]">{selectedProfile.gitUserEmail}</span>
              {selectedEp.keyPath && !isHttpRemote && (
                <span className="inline-flex items-center gap-1 font-mono text-[10.5px]">
                  <KeyRound className="h-3 w-3 opacity-70" />
                  {keyBasename(selectedEp.keyPath)}
                </span>
              )}
            </div>
          )}
        </div>

        {/* 3. Empty Remote URL */}
        <div className="space-y-1.5">
          <div className="flex items-center justify-between gap-2">
            <Label>{zh ? "3. 空仓库 SSH 地址" : "3. Empty remote URL"}</Label>
            {newRepoLink && (
              <button
                type="button"
                onClick={() =>
                  void openExternalUrl(newRepoLink.url).catch((err) =>
                    addToast("error", parseBackendError(err).message),
                  )
                }
                className="inline-flex items-center gap-1 text-[11px] text-link hover:underline underline-offset-2 cursor-pointer"
              >
                <span>{zh ? `去 ${newRepoLink.label} 新建` : `New on ${newRepoLink.label}`}</span>
                <ExternalLink className="h-3 w-3" />
              </button>
            )}
          </div>
          <Input
            className="font-mono text-[12px]"
            value={rawUrl}
            disabled={running}
            onChange={(e) => {
              setRawUrl(e.target.value);
              setResult(null);
              setErrorMsg(null);
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter" && canSubmit && !result) {
                e.preventDefault();
                void handleSubmit();
              }
            }}
            placeholder="git@github.com:alice/my-project.git"
          />
          {rawUrl.trim().length > 4 && previewFresh && preview && !preview.valid ? (
            <p className="text-[11px] text-red-600 dark:text-red-400 px-0.5">
              {t.clone.invalidUrl}
            </p>
          ) : finalRemoteUrl && finalRemoteUrl !== rawUrl.trim() ? (
            <p className="font-mono text-[10.5px] text-muted-foreground break-all px-0.5">
              {zh ? "将使用别名地址：" : "Using alias URL: "}
              <span className="text-foreground/90">{finalRemoteUrl}</span>
            </p>
          ) : (
            <p className="text-[11px] text-muted-foreground px-0.5">
              {zh
                ? "建仓时不要勾选 README / .gitignore / License。"
                : "Create the repo empty (no README, .gitignore, or License)."}
            </p>
          )}
          {originDiffers && dirStatus?.originUrl && (
            <label className="flex items-start gap-2 rounded-[8px] border border-amber-500/35 bg-amber-500/10 px-3 py-2 text-[11px] text-amber-800 dark:text-amber-300 cursor-pointer">
              <input
                type="checkbox"
                className="mt-0.5 accent-primary"
                checked={replaceOrigin}
                disabled={running}
                onChange={(e) => setReplaceOrigin(e.target.checked)}
              />
              <span className="break-all">
                {zh
                  ? `该仓库已绑定 origin（${dirStatus.originUrl}），勾选以替换`
                  : `Replace existing origin (${dirStatus.originUrl})`}
              </span>
            </label>
          )}
        </div>

        {/* 4. Branch & Commit Message */}
        <div className={cn("grid grid-cols-1 gap-3", willCommit && "sm:grid-cols-[136px_1fr]")}>
          <div className="space-y-1.5">
            <Label>{zh ? "4. 分支" : "4. Branch"}</Label>
            <Input
              className="font-mono text-[12px]"
              value={branch}
              disabled={running}
              onChange={(e) => {
                setBranchManual(true);
                setBranch(e.target.value);
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter" && canSubmit && !result) {
                  e.preventDefault();
                  void handleSubmit();
                }
              }}
              placeholder="main"
            />
          </div>
          {willCommit && (
            <div className="space-y-1.5">
              <Label>{zh ? "提交说明" : "Commit message"}</Label>
              <Input
                className="text-[12px]"
                value={commitMessage}
                disabled={running}
                onChange={(e) => setCommitMessage(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && canSubmit && !result) {
                    e.preventDefault();
                    void handleSubmit();
                  }
                }}
                placeholder="feat: initial commit"
              />
            </div>
          )}
        </div>

        {/* Collapsible Advanced Options & Command Preview */}
        <div className="rounded-[9px] border border-border/80 bg-muted/15">
          <div className="flex items-center justify-between gap-2 px-3 py-2">
            <button
              type="button"
              onClick={() => setAdvancedOpen((v) => !v)}
              className="inline-flex items-center gap-1.5 text-[11.5px] font-medium text-muted-foreground hover:text-foreground transition-colors cursor-pointer"
            >
              {advancedOpen ? (
                <ChevronDown className="h-3.5 w-3.5" />
              ) : (
                <ChevronRight className="h-3.5 w-3.5" />
              )}
              <span>{zh ? "高级选项与命令预览" : "Advanced & commands"}</span>
              {(bindOnly || writeLocalFallback || useSshCommand) && (
                <span className="h-1.5 w-1.5 rounded-full bg-primary" />
              )}
            </button>
            <div className="flex items-center gap-2.5 text-[10.5px] text-muted-foreground">
              {!isHttpRemote && selectedEp && (
                <span className="hidden sm:inline font-mono">
                  {selectedProfile?.routeStrategy === "ssh_command" || useSshCommand
                    ? zh
                      ? "指定私钥推送"
                      : "Pinned key"
                    : usingDistinctAlias
                      ? preferredAlias
                      : selectedEp.hostname}
                </span>
              )}
              <button
                type="button"
                onClick={async () => {
                  const ok = await copyToClipboard(commandPreview);
                  if (!ok) {
                    addToast("error", zh ? "复制失败" : "Copy failed");
                    return;
                  }
                  setCopiedCmd(true);
                  if (copyTimerRef.current !== null) {
                    window.clearTimeout(copyTimerRef.current);
                  }
                  copyTimerRef.current = window.setTimeout(() => {
                    copyTimerRef.current = null;
                    setCopiedCmd(false);
                  }, 1500);
                }}
                className="inline-flex items-center gap-1 hover:text-foreground cursor-pointer transition-colors"
              >
                {copiedCmd ? (
                  <Check className="h-3 w-3 text-emerald-500" />
                ) : (
                  <Copy className="h-3 w-3" />
                )}
                {zh ? "复制命令" : "Copy"}
              </button>
            </div>
          </div>

          {advancedOpen && (
            <div className="space-y-3 border-t border-border/70 px-3 py-3">
              {!isHttpRemote &&
                aliasOptions.length > 1 &&
                selectedProfile?.routeStrategy !== "ssh_command" && (
                  <div className="flex items-center justify-between gap-3">
                    <div className="flex items-center gap-1 shrink-0">
                      <Label className="text-[11.5px]">
                        {zh ? "SSH 连接入口" : "SSH host / alias"}
                      </Label>
                      <InfoTip
                        content={
                          zh
                            ? "通常保持自动选中即可：主号（该站默认）或已开启「自动重写原链接到别名」的副号优先用原域名；未开启自动重写的副号优先用别名，避免后续在终端/IDE 直接推送时用错主号私钥。"
                            : "Usually keep the preselected option: default-host accounts and aliases with auto-rewrite keep the original domain; other secondary accounts use an alias so later git pushes pick the right key."
                        }
                      />
                    </div>
                    <Select
                      className="max-w-[260px]"
                      value={keepOriginalUrl ? selectedEp?.hostname ?? "" : preferredAlias}
                      disabled={running}
                      onChange={(e) => {
                        const val = e.target.value;
                        setProfileManual(true);
                        setAliasManual(true);
                        setPreferredAlias(val);
                        setKeepOriginalUrl(
                          Boolean(
                            selectedEp &&
                              val.toLowerCase() === selectedEp.hostname.trim().toLowerCase(),
                          ),
                        );
                      }}
                    >
                      {aliasOptions.map((opt) => {
                        const isOrig = Boolean(
                          selectedEp &&
                            opt.toLowerCase() === selectedEp.hostname.trim().toLowerCase(),
                        );
                        const recommendedHost =
                          selectedEp?.isDefaultHost || matchesAutoRewriteForUrl
                            ? selectedEp?.hostname.trim().toLowerCase()
                            : distinctAlias?.toLowerCase();
                        const isRec = opt.toLowerCase() === recommendedHost;
                        const roleTag = isOrig
                          ? selectedEp?.isDefaultHost
                            ? zh
                              ? "该站默认"
                              : "default"
                            : zh
                              ? "原域名"
                              : "original"
                          : zh
                            ? "别名"
                            : "alias";
                        return (
                          <option key={opt} value={opt}>
                            {opt}（{roleTag}
                            {isRec ? (zh ? " · 推荐" : " · recommended") : ""}）
                          </option>
                        );
                      })}
                    </Select>
                  </div>
                )}

              <div className="space-y-2 text-[11.5px] text-muted-foreground">
                {!bindOnly && dirStatus?.hasCommits && dirStatus.hasUncommittedChanges && (
                  <label className="flex items-center gap-2 text-foreground/85 cursor-pointer">
                    <input
                      type="checkbox"
                      className="accent-primary"
                      checked={createCommit}
                      disabled={running}
                      onChange={(e) => setCreateCommit(e.target.checked)}
                    />
                    <span>
                      {zh
                        ? "推送前先提交当前未保存的改动"
                        : "Commit uncommitted changes before pushing"}
                    </span>
                  </label>
                )}
                <label className="flex items-center gap-2 text-foreground/85 cursor-pointer">
                  <input
                    type="checkbox"
                    className="accent-primary"
                    checked={bindOnly}
                    disabled={running}
                    onChange={(e) => setBindOnly(e.target.checked)}
                  />
                  <span>
                    {zh
                      ? "仅初始化并绑定远程地址，暂不提交和推送"
                      : "Init and bind origin only (skip commit & push)"}
                  </span>
                </label>
                <div className="flex items-center gap-1.5">
                  <label className="flex items-center gap-2 cursor-pointer">
                    <input
                      type="checkbox"
                      className="accent-primary"
                      checked={writeLocalFallback}
                      disabled={running}
                      onChange={(e) => setWriteLocalFallback(e.target.checked)}
                    />
                    <span>
                      {zh
                        ? "自动规则未命中时，兜底仅写入当前项目配置"
                        : "Fallback to repo-local identity if no rule matches"}
                    </span>
                  </label>
                  <InfoTip
                    content={
                      zh
                        ? "若全局规则已命中目标账号，此选项不会触发；仅在完全未命中时生效：不勾选会中止防串号，勾选会把所选账号的姓名和邮箱写入此项目的 .git/config。"
                        : "Only used when no global rule matches the selected account. Unchecked aborts to avoid mix-ups; checked writes user.name/email to this repo's .git/config."
                    }
                  />
                </div>
              </div>

              <pre className="overflow-x-auto rounded-[7px] border border-border/70 bg-card px-3 py-2 font-mono text-[10.5px] leading-relaxed text-foreground/85">
                {commandPreview}
              </pre>
            </div>
          )}
        </div>

        {/* Progress & streaming output */}
        {(running || logs.length > 0) && (
          <div className="space-y-1.5">
            <div className="h-1.5 w-full overflow-hidden rounded-full bg-muted">
              <div
                className="h-full bg-primary transition-all duration-200"
                style={{ width: `${Math.max(5, Math.min(100, percent))}%` }}
              />
            </div>
            <pre
              ref={logRef}
              className="max-h-36 overflow-auto rounded-[8px] border border-border bg-terminal-bg px-3 py-2 font-mono text-[10.5px] leading-relaxed text-terminal-fg"
            >
              {logs.join("\n")}
            </pre>
          </div>
        )}

        {errorMsg && (
          <div className="flex items-start gap-2 rounded-[9px] border border-red-500/35 bg-red-500/[0.08] px-3 py-2.5 text-[11.5px] text-red-600 dark:text-red-400">
            <XCircle className="h-4 w-4 shrink-0 mt-0.5" />
            <span className="break-all">{errorMsg}</span>
          </div>
        )}

        {result && (
          <div className="flex flex-wrap items-center justify-between gap-2 rounded-[9px] border border-emerald-500/35 bg-emerald-500/[0.08] px-3.5 py-2.5 text-[11.5px]">
            <div className="flex items-start gap-2 min-w-0">
              <CheckCircle2 className="h-4 w-4 shrink-0 text-emerald-600 dark:text-emerald-400 mt-0.5" />
              <div className="min-w-0 space-y-0.5">
                <div className="font-medium text-foreground">
                  {result.pushed
                    ? zh
                      ? `推送成功（origin/${result.branch} · ${(result.durationMs / 1000).toFixed(1)}s）`
                      : `Pushed to origin/${result.branch} (${(result.durationMs / 1000).toFixed(1)}s)`
                    : zh
                      ? "已完成初始化并绑定远程仓库"
                      : "Initialized and bound origin remote"}
                </div>
                <div className="font-mono text-[10.5px] text-muted-foreground truncate">
                  {result.repo.effectiveName || "—"} &lt;{result.repo.effectiveEmail || "—"}&gt;
                  {result.usedLocalIdentity
                    ? zh
                      ? "（已写入本仓库 .git/config）"
                      : " (repo-local)"
                    : ""}
                </div>
              </div>
            </div>
            {!resultInsideScanRoots && parentDirOfResult && (
              <Button
                variant="outline"
                size="xs"
                disabled={addingRoot}
                onClick={() => void handleAddParentToRoots()}
              >
                {zh ? "加入扫描目录" : "Add to Scan Roots"}
              </Button>
            )}
          </div>
        )}
      </div>
    </Modal>
  );
}
