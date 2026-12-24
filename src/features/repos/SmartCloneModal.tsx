import { useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  Code2,
  Copy,
  Download,
  FolderOpen,
  Terminal,
  XCircle,
} from "lucide-react";
import { Badge, Button, Input, Label, Modal, Select } from "@/components/ui";
import { api } from "@/lib/ipc";
import {
  buildSshCommandPreview,
  copyToClipboard,
  isTauriRuntime,
  matchesEndpointInsteadOf,
  parseBackendError,
  pickDirectory,
  quotePosixShellArg,
} from "@/lib/utils";
import { countDraftChanges, useAppStore, useI18n } from "@/stores/appStore";
import type { CloneUrlPreview, SmartCloneResult } from "@/types/models";

export function SmartCloneModal() {
  const { zh, t } = useI18n();
  const open = useAppStore((s) => s.showCloneModal);
  const initialUrl = useAppStore((s) => s.cloneInitialUrl);
  const setOpen = useAppStore((s) => s.setShowCloneModal);
  const committed = useAppStore((s) => s.committedConfig);
  const draft = useAppStore((s) => s.draftConfig);
  const settings = useAppStore((s) => s.settings);
  const health = useAppStore((s) => s.health);
  const saveSettings = useAppStore((s) => s.saveSettings);
  const scanRepos = useAppStore((s) => s.scanRepos);
  const navigateToRepos = useAppStore((s) => s.navigateToRepos);
  const addToast = useAppStore((s) => s.addToast);

  const isReadOnly = committed.protectionMode === "read_only";
  const hasPendingDraft = useMemo(
    () => countDraftChanges(committed, draft) > 0,
    [committed, draft],
  );

  const [rawUrl, setRawUrl] = useState("");
  const [profileId, setProfileId] = useState("");
  const [profileManual, setProfileManual] = useState(false);
  const [endpointId, setEndpointId] = useState("");
  const [preferredAlias, setPreferredAlias] = useState("");
  const [preferSshScheme, setPreferSshScheme] = useState(false);
  const [keepOriginalUrl, setKeepOriginalUrl] = useState(false);
  const [keepOriginalManual, setKeepOriginalManual] = useState(false);
  const [parentDir, setParentDir] = useState("");
  const [folderName, setFolderName] = useState("");
  const [folderManual, setFolderManual] = useState(false);

  const [preview, setPreview] = useState<CloneUrlPreview | null>(null);
  const [previewing, setPreviewing] = useState(false);
  const [cloning, setCloning] = useState(false);
  const [percent, setPercent] = useState<number>(0);
  const [logs, setLogs] = useState<string[]>([]);
  const [result, setResult] = useState<SmartCloneResult | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const previewSeqRef = useRef(0);
  const logRef = useRef<HTMLPreElement | null>(null);

  const profiles = useMemo(() => {
    const enabled = committed.profiles.filter((p) => p.enabled);
    return enabled.length > 0 ? enabled : committed.profiles;
  }, [committed.profiles]);

  const profilesRef = useRef(profiles);
  profilesRef.current = profiles;
  const profileManualRef = useRef(profileManual);
  profileManualRef.current = profileManual;
  const folderManualRef = useRef(folderManual);
  folderManualRef.current = folderManual;
  const keepOriginalManualRef = useRef(keepOriginalManual);
  keepOriginalManualRef.current = keepOriginalManual;

  const selectedProfile = profiles.find((p) => p.id === profileId) ?? profiles[0];
  const selectedEp =
    selectedProfile?.endpoints.find((e) => e.id === endpointId) ??
    selectedProfile?.endpoints[0];

  const aliasOptions = useMemo(() => {
    if (!selectedEp) return [];
    const list: string[] = [];
    for (const a of selectedEp.aliases) {
      if (a.trim() && !list.includes(a.trim())) list.push(a.trim());
    }
    if (selectedEp.hostname.trim() && !list.includes(selectedEp.hostname.trim())) {
      list.push(selectedEp.hostname.trim());
    }
    return list;
  }, [selectedEp]);

  const resetForm = () => {
    previewSeqRef.current++;
    setPreviewing(false);
    setRawUrl("");
    setProfileManual(false);
    setFolderManual(false);
    setFolderName("");
    setPreview(null);
    setLogs([]);
    setPercent(0);
    setResult(null);
    setErrorMsg(null);
    setKeepOriginalUrl(false);
    setKeepOriginalManual(false);
    setPreferSshScheme(false);
    setParentDir(
      settings.scanRoots[0] || (health?.homeDir ? `${health.homeDir}/Projects` : "~/Projects"),
    );
    const first = profiles[0];
    setProfileId(first?.id ?? "");
    const ep = first?.endpoints[0];
    setEndpointId(ep?.id ?? "");
    setPreferredAlias(ep?.aliases[0] ?? ep?.hostname ?? "");
  };

  useEffect(() => {
    if (open) {
      resetForm();
      if (initialUrl) setRawUrl(initialUrl);
    }
  }, [open, initialUrl]);

  // Listen to live `clone-progress` events from Rust backend (guarded against early unmount)
  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    void api
      .onCloneProgress((ev) => {
        if (cancelled) return;
        setLogs((prev) => [...prev.slice(-80), ev.line]);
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

  const manualProfileId = profileManual ? profileId || null : null;
  const manualEndpointId = profileManual ? endpointId || null : null;
  const manualPreferredAlias = profileManual ? preferredAlias || null : null;

  // Live preview rewrite whenever URL or manual profile/endpoint/alias selection changes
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
          preferSshScheme,
          draftConfig: committed,
        })
        .then((res) => {
          if (seq !== previewSeqRef.current) return;
          setPreview(res);
          if (res.valid) {
            if (!folderManualRef.current && res.suggestedDirName) {
              setFolderName(res.suggestedDirName);
            }
            if (!profileManualRef.current && res.suggestedProfileId) {
              const matched = profilesRef.current.find((p) => p.id === res.suggestedProfileId);
              const origHost = res.originalHost?.toLowerCase();
              const ep =
                matched?.endpoints.find(
                  (e) =>
                    origHost &&
                    (e.hostname.toLowerCase() === origHost ||
                      e.aliases.some((a) => a.toLowerCase() === origHost)),
                ) ?? matched?.endpoints[0];
              setProfileId((curr) =>
                res.suggestedProfileId && res.suggestedProfileId !== curr
                  ? res.suggestedProfileId
                  : curr,
              );
              if (!keepOriginalManualRef.current) {
                setKeepOriginalUrl(matched?.routeStrategy === "ssh_command");
              }
              if (ep) {
                setEndpointId((curr) => (ep.id !== curr ? ep.id : curr));
                const nextAlias = res.targetAliasUsed || ep.aliases[0] || ep.hostname;
                setPreferredAlias((curr) => (nextAlias !== curr ? nextAlias : curr));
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
    }, 120);
    return () => {
      previewSeqRef.current++;
      window.clearTimeout(timer);
    };
  }, [open, rawUrl, manualProfileId, manualEndpointId, manualPreferredAlias, preferSshScheme, committed]);

  if (!open) return null;

  const previewFresh = Boolean(
    !previewing && preview && preview.rawUrl.trim() === rawUrl.trim(),
  );

  const finalUrl = keepOriginalUrl
    ? rawUrl.trim()
    : previewFresh && preview?.rewrittenUrl
      ? preview.rewrittenUrl
      : rawUrl.trim();

  const isHttpFinal = /^https?:\/\//i.test(finalUrl);
  const usingDistinctAlias = useMemo(() => {
    if (!selectedEp || !finalUrl || isHttpFinal) return false;
    const hostMatch =
      finalUrl.match(/^[a-z]+:\/\/(?:[^@/]+@)?([^/:]+)/i) ??
      finalUrl.match(/^[^@]+@([^:]+):/);
    const host = hostMatch?.[1]?.toLowerCase();
    if (!host) return false;
    return (
      host !== selectedEp.hostname.trim().toLowerCase() &&
      selectedEp.aliases.some((a) => a.trim().toLowerCase() === host)
    );
  }, [selectedEp, finalUrl, isHttpFinal]);

  const matchesAutoRewrite = useMemo(
    () => matchesEndpointInsteadOf(rawUrl, selectedProfile, selectedEp),
    [rawUrl, selectedProfile, selectedEp],
  );

  const useSshCommand = Boolean(
    !isHttpFinal &&
      selectedProfile &&
      selectedEp?.keyPath.trim() &&
      (selectedProfile.routeStrategy === "ssh_command" ||
        (keepOriginalUrl &&
          !usingDistinctAlias &&
          !selectedEp.isDefaultHost &&
          !matchesAutoRewrite)),
  );

  const sshCommandPreview =
    useSshCommand && selectedEp?.keyPath.trim()
      ? buildSshCommandPreview(selectedEp.keyPath, selectedEp.port)
      : null;

  const canClone = Boolean(
    !isReadOnly &&
      !cloning &&
      !result &&
      previewFresh &&
      preview?.valid &&
      finalUrl &&
      parentDir.trim() &&
      folderName.trim(),
  );

  const cloneDisabledReason = isReadOnly
    ? zh
      ? "只读模式下禁止直接执行克隆，可复制下方 git clone 命令在终端运行"
      : "Direct clone is disabled in Read-Only mode; copy the git clone command instead"
    : !rawUrl.trim()
      ? zh
        ? "请先粘贴仓库克隆地址"
        : "Paste a repository URL first"
      : previewing
        ? zh
          ? "正在解析仓库地址..."
          : "Parsing repository URL..."
        : !previewFresh || !preview?.valid
          ? t.clone.invalidUrl
          : !parentDir.trim()
            ? zh
              ? "请填写或选择保存父目录"
              : "Choose a destination parent folder"
            : !folderName.trim()
              ? zh
                ? "请填写克隆后的文件夹名"
                : "Enter a folder name"
              : undefined;

  const handleClone = async () => {
    if (!canClone) {
      return;
    }
    setCloning(true);
    setLogs([]);
    setPercent(5);
    setErrorMsg(null);
    setResult(null);
    try {
      const res = await api.runSmartClone({
        cloneUrl: finalUrl,
        parentDir: parentDir.trim(),
        folderName: folderName.trim(),
        profileId: useSshCommand ? (selectedProfile?.id ?? null) : null,
        endpointId: useSshCommand ? (selectedEp?.id ?? null) : null,
        useSshCommand,
      });
      setPercent(100);
      setResult(res);
      addToast(
        "success",
        zh
          ? `克隆完成：${res.repo.name}（${(res.durationMs / 1000).toFixed(1)}s）`
          : `Cloned ${res.repo.name} in ${(res.durationMs / 1000).toFixed(1)}s`,
      );
      // Offer automatic scan refresh if parentDir is within existing roots, or append if none configured
      if (settings.scanRoots.length === 0) {
        const nextRoots = [parentDir.trim()];
        const ok = await saveSettings({ scanRoots: nextRoots });
        if (ok) void scanRepos({ roots: nextRoots });
      } else {
        void scanRepos();
      }
    } catch (err) {
      const msg = parseBackendError(err).message;
      setErrorMsg(msg);
      addToast("error", msg);
    } finally {
      setCloning(false);
    }
  };

  return (
    <Modal
      open={open}
      onClose={cloning ? undefined : () => setOpen(false)}
      title={t.clone.title}
      subtitle={t.clone.subtitle}
      widthClass="max-w-2xl"
      footer={
        <>
          <span className="text-[11px] text-muted-foreground font-mono truncate max-w-[260px]" title={result ? undefined : cloneDisabledReason}>
            {result
              ? `${(result.durationMs / 1000).toFixed(1)}s`
              : !canClone && !cloning && cloneDisabledReason
                ? cloneDisabledReason
                : ""}
          </span>
          <div className="flex items-center gap-2 shrink-0">
            {result ? (
              <>
                <Button variant="outline" size="sm" onClick={resetForm}>
                  {t.clone.cloneAnother}
                </Button>
                <Button
                  size="sm"
                  onClick={() => {
                    setOpen(false);
                    navigateToRepos({ query: result.repo.name });
                  }}
                >
                  {t.clone.viewInRepos}
                </Button>
              </>
            ) : (
              <>
                <Button
                  variant="outline"
                  size="sm"
                  disabled={cloning}
                  onClick={() => setOpen(false)}
                >
                  {t.common.cancel}
                </Button>
                <Button
                  size="sm"
                  disabled={!canClone}
                  title={cloneDisabledReason}
                  onClick={() => void handleClone()}
                >
                  <Download className="h-3.5 w-3.5" />
                  {cloning ? t.clone.cloning : t.clone.startClone}
                </Button>
              </>
            )}
          </div>
        </>
      }
    >
      <div className="space-y-4">
        {isReadOnly && (
          <div className="flex items-start gap-2 rounded-[8px] border border-amber-500/35 bg-amber-500/10 px-3 py-2 text-[11.5px] text-amber-800 dark:text-amber-300">
            <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <span>
              {zh
                ? "当前处于只读观察模式，应用内克隆已禁用；你仍可解析地址并复制下方 git clone 命令在终端运行。"
                : "Read-Only mode is active; in-app clone is disabled, but you can still preview & copy the git clone command below."}
            </span>
          </div>
        )}
        {hasPendingDraft && (
          <div className="flex items-start gap-2 rounded-[8px] border border-amber-500/35 bg-amber-500/10 px-3 py-2 text-[11px] text-amber-800 dark:text-amber-300">
            <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <span>
              {zh
                ? "智能克隆使用已应用到磁盘的配置；你有未应用的草稿变更，如需使用新草稿账号请先点击顶部「待应用」写入。"
                : "Smart Clone uses applied config on disk. Apply your pending draft changes first if you need newly staged profiles."}
            </span>
          </div>
        )}
        {/* Raw URL input */}
        <div>
          <Label>{t.clone.rawUrl}</Label>
          <Input
            className="font-mono text-[12px]"
            disabled={cloning || Boolean(result)}
            value={rawUrl}
            onChange={(e) => {
              const val = e.target.value;
              setRawUrl(val);
              if (!val.trim()) {
                previewSeqRef.current++;
                setPreview(null);
                setPreviewing(false);
              }
            }}
            placeholder={t.clone.rawUrlPh}
            onKeyDown={(e) => {
              if (e.key === "Enter" && canClone) {
                e.preventDefault();
                void handleClone();
              }
            }}
            autoFocus
          />
          {rawUrl.trim().length > 4 && previewFresh && preview && !preview.valid && (
            <p className="mt-1 text-[11.5px] text-red-600 dark:text-red-400">
              {t.clone.invalidUrl}
            </p>
          )}
        </div>

        {/* Profile & Alias selector */}
        <div className="grid gap-3 sm:grid-cols-2">
          <div>
            <div className="flex items-center justify-between mb-1">
              <Label className="mb-0">{t.repos.targetProfile}</Label>
              {preview?.suggestedProfileId &&
                !profileManual &&
                preview.suggestedProfileId === profileId && (
                  <Badge variant="success" className="text-[10px] py-0">
                    {t.clone.autoMatched}
                  </Badge>
                )}
            </div>
            <Select
              disabled={cloning || Boolean(result) || profiles.length === 0}
              value={profileId}
              onChange={(e) => {
                const pid = e.target.value;
                setProfileManual(true);
                setProfileId(pid);
                const p = profiles.find((x) => x.id === pid);
                const ep = p?.endpoints[0];
                setEndpointId(ep?.id ?? "");
                setPreferredAlias(ep?.aliases[0] ?? ep?.hostname ?? "");
                setKeepOriginalManual(false);
                setKeepOriginalUrl(p?.routeStrategy === "ssh_command");
              }}
            >
              {profiles.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name} ({p.gitUserEmail})
                </option>
              ))}
            </Select>
          </div>

          <div>
            <Label>{t.repos.targetAlias}</Label>
            <Select
              className="font-mono"
              disabled={cloning || Boolean(result) || keepOriginalUrl || aliasOptions.length === 0}
              value={preferredAlias}
              onChange={(e) => {
                setProfileManual(true);
                setPreferredAlias(e.target.value);
              }}
            >
              {aliasOptions.map((a) => (
                <option key={a} value={a}>
                  {a}
                </option>
              ))}
            </Select>
          </div>
        </div>

        {selectedProfile && selectedProfile.endpoints.length > 1 && (
          <div>
            <Label>{t.repos.targetEndpoint}</Label>
            <Select
              className="font-mono"
              disabled={cloning || Boolean(result)}
              value={endpointId}
              onChange={(e) => {
                setProfileManual(true);
                setEndpointId(e.target.value);
                const ep = selectedProfile.endpoints.find((x) => x.id === e.target.value);
                if (ep) setPreferredAlias(ep.aliases[0] ?? ep.hostname);
                setKeepOriginalManual(false);
                setKeepOriginalUrl(selectedProfile.routeStrategy === "ssh_command");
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

        <div className="flex flex-wrap gap-x-5 gap-y-1.5 text-[11.5px] text-muted-foreground">
          <label className="flex items-center gap-1.5 cursor-pointer">
            <input
              type="checkbox"
              className="rounded accent-primary"
              disabled={cloning || Boolean(result) || keepOriginalUrl}
              checked={preferSshScheme}
              onChange={(e) => setPreferSshScheme(e.target.checked)}
            />
            <span>{t.repos.preferSshScheme}</span>
          </label>
          <label className="flex items-center gap-1.5 cursor-pointer">
            <input
              type="checkbox"
              className="rounded accent-primary"
              disabled={cloning || Boolean(result)}
              checked={keepOriginalUrl}
              onChange={(e) => {
                setKeepOriginalManual(true);
                setKeepOriginalUrl(e.target.checked);
              }}
            />
            <span>{t.clone.useOriginalUrl}</span>
          </label>
        </div>

        {/* Final rewritten URL readout */}
        {previewFresh && preview?.valid && (
          <div className="rounded-[9px] border border-border bg-muted/65 px-3.5 py-2.5">
            <div className="flex items-center justify-between gap-2">
              <span className="text-[11px] font-medium text-muted-foreground">
                {t.clone.rewrittenUrl}
              </span>
              <Button
                variant="ghost"
                size="xs"
                onClick={async () => {
                  const cmd = sshCommandPreview
                    ? `git clone -c ${quotePosixShellArg(`core.sshCommand=${sshCommandPreview}`)} ${quotePosixShellArg(finalUrl)}`
                    : `git clone ${quotePosixShellArg(finalUrl)}`;
                  const ok = await copyToClipboard(cmd);
                  addToast(
                    ok ? "success" : "error",
                    ok ? t.common.copied : zh ? "复制失败，请重试" : "Failed to copy",
                  );
                }}
              >
                <Copy className="h-3 w-3" />
                git clone
              </Button>
            </div>
            <div className="mt-0.5 font-mono text-[12px] font-semibold text-foreground break-all">
              {finalUrl}
            </div>
          </div>
        )}

        {/* Destination path & folder name */}
        <div className="grid gap-3 sm:grid-cols-3">
          <div className="sm:col-span-2">
            <Label>{t.clone.parentDir}</Label>
            <div className="flex gap-1.5">
              <Input
                className="font-mono text-[12px]"
                disabled={cloning || Boolean(result)}
                value={parentDir}
                onChange={(e) => setParentDir(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && canClone) {
                    e.preventDefault();
                    void handleClone();
                  }
                }}
                placeholder="~/Projects"
              />
              <Button
                variant="outline"
                className="shrink-0"
                aria-label={t.profiles.pickDir}
                title={t.profiles.pickDir}
                disabled={cloning || Boolean(result)}
                onClick={async () => {
                  try {
                    const picked = await pickDirectory(t.clone.parentDir);
                    if (picked) setParentDir(picked);
                  } catch (err) {
                    addToast("error", parseBackendError(err).message);
                  }
                }}
              >
                <FolderOpen className="h-3.5 w-3.5" />
              </Button>
            </div>
          </div>
          <div>
            <Label>{t.clone.folderName}</Label>
            <Input
              className="font-mono text-[12px]"
              disabled={cloning || Boolean(result)}
              value={folderName}
              onChange={(e) => {
                setFolderManual(true);
                setFolderName(e.target.value);
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter" && canClone) {
                  e.preventDefault();
                  void handleClone();
                }
              }}
              placeholder="my-repo"
            />
          </div>
        </div>

        {/* Live Progress */}
        {(cloning || logs.length > 0) && (
          <div className="space-y-1.5">
            <div className="flex items-center justify-between text-[11px] text-muted-foreground">
              <span>{t.clone.progressTitle}</span>
              <span className="font-mono">{percent}%</span>
            </div>
            <div className="h-1.5 w-full overflow-hidden rounded-full bg-track">
              <div
                className="h-full bg-primary transition-all duration-200"
                style={{ width: `${Math.max(cloning ? 8 : 0, percent)}%` }}
              />
            </div>
            <pre
              ref={logRef}
              className="max-h-36 overflow-y-auto rounded-lg border border-border bg-terminal-bg p-2.5 font-mono text-[10.5px] leading-relaxed text-terminal-fg"
            >
              {logs.join("\n")}
            </pre>
          </div>
        )}

        {errorMsg && (
          <div className="flex items-start gap-2 rounded-lg border border-red-500/35 bg-red-500/10 p-3 text-[12px] text-red-700 dark:text-red-300">
            <XCircle className="mt-0.5 h-4 w-4 shrink-0" />
            <span className="font-mono text-[11.5px] break-all">{errorMsg}</span>
          </div>
        )}

        {/* Post-Clone Automatic Identity Verification */}
        {result && (
          <div className="rounded-lg border border-emerald-500/35 bg-emerald-500/[0.07] p-3.5 space-y-2.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2 text-[13px] font-semibold text-emerald-800 dark:text-emerald-300">
                <CheckCircle2 className="h-4 w-4" />
                {t.clone.doneTitle}
              </div>
              <Badge
                variant={
                  result.repo.identitySource === "rule"
                    ? "success"
                    : result.repo.identitySource === "missing"
                      ? "destructive"
                      : "warning"
                }
              >
                {result.repo.identitySource === "rule"
                  ? t.repos.sourceRule
                  : result.repo.identitySource === "local_override"
                    ? t.repos.sourceLocal
                    : result.repo.identitySource === "global"
                      ? t.repos.sourceGlobal
                      : t.repos.sourceMissing}
              </Badge>
            </div>

            <div className="space-y-1 text-[12px]">
              <div className="font-mono text-[11.5px] text-muted-foreground">
                {result.repo.displayPath}
              </div>
              {result.repo.effectiveEmail ? (
                <div className="flex flex-wrap items-center gap-2">
                  <span className="font-medium">{result.repo.effectiveName}</span>
                  <span className="font-mono text-muted-foreground">
                    &lt;{result.repo.effectiveEmail}&gt;
                  </span>
                  {result.repo.emailOrigin && (
                    <span className="font-mono text-[10.5px] text-muted-foreground">
                      ({result.repo.emailOrigin})
                    </span>
                  )}
                </div>
              ) : (
                <div className="flex items-center gap-1.5 text-amber-700 dark:text-amber-300">
                  <AlertTriangle className="h-3.5 w-3.5" />
                  <span>{t.repos.sourceMissing}</span>
                </div>
              )}
              {result.repo.remotes[0]?.resolvedKeyId && (
                <div className="font-mono text-[11px] text-muted-foreground">
                  {zh ? "SSH 连接" : "SSH"}: {result.repo.remotes[0].resolvedHostname}
                  {result.repo.remotes[0].resolvedPort &&
                  result.repo.remotes[0].resolvedPort !== 22
                    ? `:${result.repo.remotes[0].resolvedPort}`
                    : ""}{" "}
                  · {zh ? "密钥" : "Key"}:{" "}
                  <strong className="text-foreground">{result.repo.remotes[0].resolvedKeyId}</strong>
                </div>
              )}
            </div>

            {isTauriRuntime() && (
              <div className="flex flex-wrap items-center gap-1.5 pt-1 border-t border-emerald-500/20">
                {(
                  [
                    {
                      target: "file_manager",
                      label: health?.os === "macos" ? t.repos.openFinder : t.repos.openExplorer,
                      icon: FolderOpen,
                    },
                    { target: "terminal", label: t.repos.openTerminal, icon: Terminal },
                    { target: "vs_code", label: "VS Code", icon: Code2 },
                    { target: "idea", label: "IDEA", icon: Code2 },
                  ] as const
                ).map(({ target, label, icon: Icon }) => (
                  <Button
                    key={target}
                    variant="outline"
                    size="xs"
                    onClick={async () => {
                      try {
                        await api.openRepoExternal(result.targetPath, target);
                      } catch (err) {
                        addToast("error", parseBackendError(err).message);
                      }
                    }}
                  >
                    <Icon className="h-3 w-3" />
                    {label}
                  </Button>
                ))}
              </div>
            )}
          </div>
        )}
      </div>
    </Modal>
  );
}
