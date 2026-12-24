import { useEffect, useMemo, useState } from "react";
import { ArrowRight, CheckCircle2, FolderGit2, XCircle } from "lucide-react";
import { Badge, Button, Input, Label, Modal, Select } from "@/components/ui";
import { api } from "@/lib/ipc";
import { cn, normalizeGitdirPath, parseBackendError, uid } from "@/lib/utils";
import { useAppStore, useI18n } from "@/stores/appStore";
import type { RewriteUrlPreview, ScannedRepo } from "@/types/models";

type SwitchStrategy = "rewrite_remote" | "add_gitdir" | "local_override";

export function RepoSwitchModal({
  open,
  repos,
  onClose,
  onCompleted,
}: {
  open: boolean;
  repos: ScannedRepo[];
  onClose: () => void;
  onCompleted: () => void;
}) {
  const { zh, t } = useI18n();
  const draft = useAppStore((s) => s.draftConfig);
  const openDiffPreview = useAppStore((s) => s.openDiffPreview);
  const scanRepos = useAppStore((s) => s.scanRepos);
  const addToast = useAppStore((s) => s.addToast);

  const isBatch = repos.length > 1;
  const enabledProfiles = useMemo(
    () => draft.profiles.filter((p) => p.enabled),
    [draft.profiles],
  );
  const allProfiles = enabledProfiles.length > 0 ? enabledProfiles : draft.profiles;

  const [strategy, setStrategy] = useState<SwitchStrategy>("rewrite_remote");
  const [profileId, setProfileId] = useState("");
  const [endpointId, setEndpointId] = useState("");
  const [preferredAlias, setPreferredAlias] = useState("");
  const [remoteName, setRemoteName] = useState("origin");
  const [preferSshScheme, setPreferSshScheme] = useState(false);
  const [writeSshCmd, setWriteSshCmd] = useState(false);
  const [writeSshCmdManual, setWriteSshCmdManual] = useState(false);
  const [previews, setPreviews] = useState<RewriteUrlPreview[]>([]);
  const [loadingPreview, setLoadingPreview] = useState(false);
  const [busy, setBusy] = useState(false);

  const selectedProfile = allProfiles.find((p) => p.id === profileId) ?? allProfiles[0];
  const selectedEp =
    selectedProfile?.endpoints.find((e) => e.id === endpointId) ??
    selectedProfile?.endpoints[0];

  const availableRemoteNames = useMemo(() => {
    const set = new Set<string>(["origin"]);
    for (const r of repos) {
      for (const rm of r.remotes) set.add(rm.name);
    }
    return Array.from(set);
  }, [repos]);

  const aliasOptions = useMemo(() => {
    if (!selectedEp) return [];
    const list: string[] = [];
    for (const a of selectedEp.aliases) {
      if (a.trim() && !list.includes(a.trim())) list.push(a.trim());
    }
    if (selectedEp.isDefaultHost && selectedEp.hostname.trim()) {
      if (!list.includes(selectedEp.hostname.trim())) {
        list.push(selectedEp.hostname.trim());
      }
    }
    if (list.length === 0 && selectedEp.hostname.trim()) {
      list.push(selectedEp.hostname.trim());
    }
    return list;
  }, [selectedEp]);

  useEffect(() => {
    if (!open) return;
    const anyRemote = repos.some((r) => r.remotes.length > 0);
    setStrategy(anyRemote ? "rewrite_remote" : "add_gitdir");
    const initialProf =
      (repos.length === 1 && repos[0].matchedProfileId
        ? allProfiles.find((p) => p.id !== repos[0].matchedProfileId)
        : null) ?? allProfiles[0];
    setProfileId(initialProf?.id ?? "");
    const ep = initialProf?.endpoints[0];
    setEndpointId(ep?.id ?? "");
    const firstAlias = ep?.aliases.map((a) => a.trim()).find(Boolean);
    setPreferredAlias(firstAlias ?? ep?.hostname.trim() ?? "");
    setRemoteName("origin");
    setPreferSshScheme(false);
    setWriteSshCmdManual(false);
    setWriteSshCmd(initialProf?.routeStrategy === "ssh_command");
  }, [open, repos]);

  useEffect(() => {
    if (!selectedProfile) return;
    const ep =
      selectedProfile.endpoints.find((e) => e.id === endpointId) ??
      selectedProfile.endpoints[0];
    if (ep && ep.id !== endpointId) setEndpointId(ep.id);
    if (aliasOptions.length > 0 && !aliasOptions.includes(preferredAlias)) {
      setPreferredAlias(aliasOptions[0]);
    } else if (aliasOptions.length === 0 && preferredAlias !== "") {
      setPreferredAlias("");
    }
    if (!writeSshCmdManual) {
      setWriteSshCmd(selectedProfile.routeStrategy === "ssh_command");
    }
  }, [selectedProfile?.id, endpointId, aliasOptions, preferredAlias, writeSshCmdManual]);

  useEffect(() => {
    if (!open || strategy !== "rewrite_remote" || !selectedProfile || !selectedEp || repos.length === 0) {
      setPreviews([]);
      return;
    }
    let active = true;
    setLoadingPreview(true);
    void api
      .previewRepoRewrite({
        repoPaths: repos.map((r) => r.path),
        remoteName,
        profileId: selectedProfile.id,
        endpointId: selectedEp.id,
        preferredAlias: preferredAlias || null,
        preferSshScheme,
        draftConfig: draft,
      })
      .then((res) => {
        if (active) setPreviews(res);
      })
      .catch((err) => {
        if (active) {
          setPreviews([]);
          addToast("error", parseBackendError(err).message);
        }
      })
      .finally(() => {
        if (active) setLoadingPreview(false);
      });
    return () => {
      active = false;
    };
  }, [open, strategy, selectedProfile?.id, selectedEp?.id, preferredAlias, remoteName, preferSshScheme, repos, draft, addToast]);

  if (!open || repos.length === 0) return null;

  const canRewriteCount = previews.filter((p) => p.canRewrite).length;

  const handleConfirm = async () => {
    if (!selectedProfile) return;

    if (strategy === "add_gitdir") {
      const next = structuredClone(draft);
      const prof = next.profiles.find((p) => p.id === selectedProfile.id);
      if (!prof) return;
      const newDirs = repos
        .map((r) => normalizeGitdirPath(r.displayPath))
        .filter(Boolean);
      let gitdirScope = prof.scopes.find((s) => s.kind === "gitdir" && s.enabled);
      if (!gitdirScope) {
        gitdirScope = {
          id: uid("sc"),
          endpointId: null,
          kind: "gitdir",
          values: [],
          protocols: [],
          caseInsensitiveVariants: false,
          autoRewriteUrl: false,
          enabled: true,
        };
        prof.scopes.push(gitdirScope);
      }
      for (const d of newDirs) {
        const normD = d.trim().replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();
        if (
          !gitdirScope.values.some(
            (v) => v.trim().replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase() === normD,
          )
        ) {
          gitdirScope.values.push(d);
        }
      }
      onClose();
      await openDiffPreview({
        config: next,
        reason: zh
          ? `为 ${repos.length} 个仓库绑定目录规则 → ${selectedProfile.name}`
          : `Bind folder rule for ${repos.length} repo(s) → ${selectedProfile.name}`,
        forced: true,
        onApplied: onCompleted,
      });
      return;
    }

    setBusy(true);
    try {
      const result = await api.switchReposAccount({
        repoPaths: repos.map((r) => r.path),
        mode: strategy,
        remoteName,
        profileId: selectedProfile.id,
        endpointId: selectedEp?.id ?? null,
        preferredAlias: preferredAlias || null,
        preferSshScheme,
        writeSshCommand: writeSshCmd,
        draftConfig: draft,
      });
      const failedDetail = result.items.find((it) => !it.success)?.detail;
      addToast(
        result.failed === 0 ? "success" : result.succeeded === 0 ? "error" : "warning",
        zh
          ? `切换完成：成功 ${result.succeeded}/${result.total} 个仓库${failedDetail ? `（${failedDetail}）` : ""}`
          : `Switched ${result.succeeded}/${result.total} repository(s)${failedDetail ? ` (${failedDetail})` : ""}`,
      );
      if (result.succeeded > 0) {
        onCompleted();
        onClose();
        void scanRepos();
      }
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    } finally {
      setBusy(false);
    }
  };

  const confirmDisabled =
    busy ||
    !selectedProfile ||
    (strategy === "rewrite_remote" && (loadingPreview || !selectedEp || canRewriteCount === 0));

  return (
    <Modal
      open={open}
      onClose={busy ? undefined : onClose}
      title={t.repos.switchModalTitle}
      subtitle={
        isBatch
          ? `${repos.length} ${t.repos.scannedSummary}`
          : `${repos[0].name} · ${repos[0].displayPath}`
      }
      badge={
        isBatch ? <Badge variant="warning">{t.diffModal.forcedTag}</Badge> : undefined
      }
      widthClass="max-w-2xl"
      footer={
        <>
          <span className="text-[11.5px] text-muted-foreground">
            {isBatch ? t.repos.switchBatchNote : ""}
          </span>
          <div className="flex items-center gap-2 shrink-0">
            <Button variant="outline" size="sm" disabled={busy} onClick={onClose}>
              {t.common.cancel}
            </Button>
            <Button size="sm" disabled={confirmDisabled} onClick={() => void handleConfirm()}>
              {busy
                ? t.common.loading
                : strategy === "add_gitdir"
                  ? t.common.previewDiff
                  : t.repos.applySwitch}
            </Button>
          </div>
        </>
      }
    >
      <div className="space-y-4">
        {allProfiles.length === 0 ? (
          <div className="rounded-lg border border-amber-500/30 bg-amber-500/10 p-3 text-[12px] text-amber-800 dark:text-amber-300">
            {t.profiles.emptyTitle}
          </div>
        ) : (
          <>
            {/* Target profile selection */}
            <div className="grid gap-3 sm:grid-cols-2">
              <div>
                <Label>{t.repos.targetProfile}</Label>
                <Select
                  value={profileId}
                  onChange={(e) => {
                    const pid = e.target.value;
                    const nextProf = allProfiles.find((p) => p.id === pid);
                    setProfileId(pid);
                    setWriteSshCmdManual(false);
                    setWriteSshCmd(nextProf?.routeStrategy === "ssh_command");
                  }}
                >
                  {allProfiles.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name} ({p.gitUserEmail})
                    </option>
                  ))}
                </Select>
              </div>
              {selectedProfile && selectedProfile.endpoints.length > 1 && (
                <div>
                  <Label>{t.repos.targetEndpoint}</Label>
                  <Select
                    className="font-mono"
                    value={endpointId}
                    onChange={(e) => setEndpointId(e.target.value)}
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
            </div>

            {/* 3 switching modes */}
            <div className="space-y-2">
              {(
                [
                  {
                    id: "rewrite_remote",
                    title: t.repos.modeRewrite,
                    desc: t.repos.modeRewriteDesc,
                  },
                  {
                    id: "add_gitdir",
                    title: t.repos.modeGitdir,
                    desc: t.repos.modeGitdirDesc,
                  },
                  {
                    id: "local_override",
                    title: t.repos.modeLocal,
                    desc: t.repos.modeLocalDesc,
                  },
                ] as Array<{ id: SwitchStrategy; title: string; desc: string }>
              ).map((opt) => (
                <button
                  key={opt.id}
                  type="button"
                  onClick={() => {
                    setStrategy(opt.id);
                    setWriteSshCmdManual(false);
                    setWriteSshCmd(selectedProfile?.routeStrategy === "ssh_command");
                  }}
                  className={cn(
                    "w-full rounded-[9px] border p-3 text-left transition-all cursor-pointer",
                    strategy === opt.id
                      ? "border-foreground/40 bg-muted/75 surface-control"
                      : "border-border bg-card hover:bg-accent/50",
                  )}
                >
                  <div className="text-[12.5px] font-semibold">{opt.title}</div>
                  <p className="mt-0.5 text-[11.5px] text-muted-foreground">{opt.desc}</p>
                </button>
              ))}
            </div>

            {/* Rewrite Remote options & live preview */}
            {strategy === "rewrite_remote" && (
              <div className="space-y-3 rounded-lg border border-border bg-muted/25 p-3">
                <div className="grid gap-2.5 sm:grid-cols-2">
                  <div>
                    <Label>{t.repos.targetRemote}</Label>
                    <Select
                      className="font-mono"
                      value={remoteName}
                      onChange={(e) => setRemoteName(e.target.value)}
                    >
                      {availableRemoteNames.map((rn) => (
                        <option key={rn} value={rn}>
                          {rn}
                        </option>
                      ))}
                    </Select>
                  </div>
                  <div>
                    <Label>{t.repos.targetAlias}</Label>
                    {aliasOptions.length > 0 ? (
                      <Select
                        className="font-mono"
                        value={preferredAlias}
                        onChange={(e) => setPreferredAlias(e.target.value)}
                      >
                        {aliasOptions.map((a) => (
                          <option key={a} value={a}>
                            {a}
                          </option>
                        ))}
                      </Select>
                    ) : (
                      <Input
                        className="font-mono"
                        value={preferredAlias}
                        onChange={(e) => setPreferredAlias(e.target.value)}
                      />
                    )}
                  </div>
                </div>

                <label className="flex items-center gap-2 text-[11.5px] text-muted-foreground cursor-pointer">
                  <input
                    type="checkbox"
                    className="rounded accent-primary"
                    checked={preferSshScheme}
                    onChange={(e) => setPreferSshScheme(e.target.checked)}
                  />
                  <span>{t.repos.preferSshScheme}</span>
                </label>

                <div className="space-y-1.5">
                  <div className="text-[11px] font-semibold text-muted-foreground">
                    {t.repos.rewritePreviewTitle} ({canRewriteCount}/{repos.length})
                  </div>
                  <div className="max-h-48 overflow-y-auto divide-y divide-border/70 rounded-md border border-border bg-card text-[11px]">
                    {loadingPreview ? (
                      <div className="p-3 text-center text-muted-foreground">
                        {t.common.loading}
                      </div>
                    ) : (
                      previews.map((pv) => (
                        <div key={pv.repoPath} className="px-3 py-2 space-y-0.5">
                          <div className="flex items-center justify-between gap-2">
                            <span className="font-medium flex items-center gap-1.5">
                              {pv.canRewrite ? (
                                <CheckCircle2 className="h-3.5 w-3.5 text-emerald-500 shrink-0" />
                              ) : (
                                <XCircle className="h-3.5 w-3.5 text-amber-500 shrink-0" />
                              )}
                              {pv.repoName}
                            </span>
                            {!pv.canRewrite && (
                              <Badge variant="warning" className="whitespace-normal break-words text-left">
                                {pv.reason || t.repos.cannotRewrite}
                              </Badge>
                            )}
                          </div>
                          {pv.canRewrite && pv.newUrl && (
                            <div className="flex flex-wrap items-center gap-1.5 font-mono text-[10.5px] pl-5">
                              <span className="text-muted-foreground line-through break-all">
                                {pv.oldUrl}
                              </span>
                              <ArrowRight className="h-3 w-3 shrink-0 text-blue-500" />
                              <span className="text-emerald-700 dark:text-emerald-400 break-all">
                                {pv.newUrl}
                              </span>
                            </div>
                          )}
                        </div>
                      ))
                    )}
                  </div>
                </div>
              </div>
            )}

            {/* Local override extra option */}
            {strategy === "local_override" && selectedProfile && (
              <div className="space-y-2 rounded-lg border border-border bg-muted/25 p-3 text-[12px]">
                <div className="font-mono text-[11.5px]">
                  user.name = <strong>{selectedProfile.gitUserName}</strong>
                  <br />
                  user.email = <strong>{selectedProfile.gitUserEmail}</strong>
                </div>
                {selectedEp?.keyPath && (
                  <label className="flex items-center gap-2 text-[11.5px] text-muted-foreground cursor-pointer pt-1">
                    <input
                      type="checkbox"
                      className="rounded accent-primary"
                      checked={writeSshCmd}
                      onChange={(e) => {
                        setWriteSshCmdManual(true);
                        setWriteSshCmd(e.target.checked);
                      }}
                    />
                    <span>
                      {t.repos.alsoWriteSshCmd} (<code>{selectedEp.keyPath}</code>)
                    </span>
                  </label>
                )}
              </div>
            )}

            {/* Gitdir preview */}
            {strategy === "add_gitdir" && (
              <div className="rounded-lg border border-border bg-muted/25 p-3 space-y-1 text-[11px]">
                <div className="flex items-center gap-1.5 text-muted-foreground font-medium">
                  <FolderGit2 className="h-3.5 w-3.5 text-muted-foreground" />
                  <span>{zh ? "将写入的目录自动匹配规则：" : "Folder routing rules to add:"}</span>
                </div>
                <div className="max-h-36 overflow-y-auto space-y-0.5 font-mono">
                  {repos.map((r) => (
                    <div key={r.path} className="flex items-center gap-1.5 text-foreground">
                      <FolderGit2 className="h-3 w-3 text-muted-foreground shrink-0" />
                      <span className="truncate">
                        {r.displayPath.endsWith("/") ? r.displayPath : `${r.displayPath}/`}
                      </span>
                    </div>
                  ))}
                </div>
              </div>
            )}
          </>
        )}
      </div>
    </Modal>
  );
}
