import { useEffect, useRef, useState } from "react";
import {
  Check,
  CheckCircle2,
  Compass,
  Copy,
  Download,
  ExternalLink,
  FileJson2,
  FolderOpen,
  Monitor,
  Moon,
  RefreshCw,
  Save,
  ShieldCheck,
  Sun,
  Terminal,
  Upload,
} from "lucide-react";
import { SshiftLogo } from "@/components/PlatformIcon";
import {
  Badge,
  Button,
  Input,
  InsetGroup,
  InsetRow,
  Label,
  Modal,
  SegmentedControl,
  Select,
  StatusDot,
  Switch,
} from "@/components/ui";
import { api } from "@/lib/ipc";
import {
  cn,
  copyToClipboard,
  effectiveDefaultFallbackProfile,
  formatTime,
  isTauriRuntime,
  openExternalUrl,
  parseBackendError,
  pickOpenJsonFile,
  pickSaveJsonFile,
} from "@/lib/utils";
import { countDraftChanges, useAppStore, useI18n } from "@/stores/appStore";
import { RELEASES_URL, useUpdaterStore } from "@/stores/updaterStore";
import type {
  AppSettings,
  CloseBehavior,
  LanguageMode,
  ProtectionMode,
  RulePackImportMode,
  RulePackImportPlan,
  ThemeMode,
  ToolPaths,
  WriteMode,
} from "@/types/models";

function formatDownloadBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function SettingsPage() {
  const { zh, t } = useI18n();
  const settings = useAppStore((s) => s.settings);
  const installedTerminals = useAppStore((s) => s.installedTerminals);
  const loadInstalledTerminals = useAppStore((s) => s.loadInstalledTerminals);
  const committed = useAppStore((s) => s.committedConfig);
  const draft = useAppStore((s) => s.draftConfig);
  const saveSettings = useAppStore((s) => s.saveSettings);
  const commitOrStage = useAppStore((s) => s.commitOrStage);
  const discardDraft = useAppStore((s) => s.discardDraft);
  const enterReadOnly = useAppStore((s) => s.enterReadOnly);
  const openDiffPreview = useAppStore((s) => s.openDiffPreview);
  const setShowWizard = useAppStore((s) => s.setShowWizard);
  const loadBootstrap = useAppStore((s) => s.loadBootstrap);
  const addToast = useAppStore((s) => s.addToast);

  const currentVersion = useUpdaterStore((s) => s.currentVersion);
  const updaterConfigured = useUpdaterStore((s) => s.configured);
  const updateStatus = useUpdaterStore((s) => s.status);
  const availableVersion = useUpdaterStore((s) => s.availableVersion);
  const releaseNotes = useUpdaterStore((s) => s.releaseNotes);
  const downloadedBytes = useUpdaterStore((s) => s.downloadedBytes);
  const totalBytes = useUpdaterStore((s) => s.totalBytes);
  const updateCheckedAt = useUpdaterStore((s) => s.checkedAt);
  const updateError = useUpdaterStore((s) => s.errorMessage);
  const updateErrorPhase = useUpdaterStore((s) => s.errorPhase);
  const hasPendingUpdate = useUpdaterStore((s) => s.hasPendingUpdate);
  const initUpdaterMeta = useUpdaterStore((s) => s.initMeta);
  const checkForUpdates = useUpdaterStore((s) => s.checkForUpdates);
  const installUpdate = useUpdaterStore((s) => s.installUpdate);

  const isReadOnly = committed.protectionMode === "read_only";
  const readOnlyTip = zh
    ? "当前处于只读模式，请先切换上方防串号模式"
    : "Read-only mode active; switch guard mode above first";

  const [toolPaths, setToolPaths] = useState<ToolPaths>(() => ({ ...settings.toolPaths }));
  const [savingPaths, setSavingPaths] = useState(false);
  const [detectingTerminals, setDetectingTerminals] = useState(false);
  const [confirmReadOnlyOpen, setConfirmReadOnlyOpen] = useState(false);
  const [enteringReadOnly, setEnteringReadOnly] = useState(false);
  const [confirmCompromiseOpen, setConfirmCompromiseOpen] = useState(false);
  const [switchingCompromise, setSwitchingCompromise] = useState(false);

  // Rule pack import modal state
  const [importOpen, setImportOpen] = useState(false);
  const [importMode, setImportMode] = useState<RulePackImportMode>("merge");
  const [importJson, setImportJson] = useState("");
  const [importFilePath, setImportFilePath] = useState<string | null>(null);
  const [importPlan, setImportPlan] = useState<RulePackImportPlan | null>(null);
  const [importBusy, setImportBusy] = useState(false);
  const importSeqRef = useRef(0);
  const importModeRef = useRef<RulePackImportMode>(importMode);
  importModeRef.current = importMode;

  const closeImportModal = () => {
    importSeqRef.current++;
    setImportBusy(false);
    setImportOpen(false);
  };

  const settingsToolPathsKey = JSON.stringify(settings.toolPaths);
  const displayVersion = currentVersion ?? __APP_VERSION__;
  const pendingDraftCount = countDraftChanges(committed, draft);

  useEffect(() => {
    setToolPaths({ ...settings.toolPaths });
  }, [settingsToolPathsKey]);

  useEffect(() => {
    void initUpdaterMeta();
  }, [initUpdaterMeta]);

  useEffect(() => {
    void loadInstalledTerminals();
  }, [loadInstalledTerminals]);

  const downloadPct =
    totalBytes && totalBytes > 0
      ? Math.min(100, Math.round((downloadedBytes / totalBytes) * 100))
      : null;

  const updateBusy =
    updateStatus === "checking" ||
    updateStatus === "downloading" ||
    updateStatus === "installing";

  // Only persist the changed preference so unsaved/half-typed toolPaths are not committed silently.
  const applyImmediate = (patch: Partial<AppSettings>) => {
    void saveSettings(patch);
  };

  const handleRedetectTerminals = async () => {
    if (detectingTerminals) return;
    setDetectingTerminals(true);
    try {
      await loadInstalledTerminals(true);
      const count = useAppStore.getState().installedTerminals.length;
      addToast(
        "info",
        zh
          ? `已检测到 ${count} 个可用终端`
          : `Detected ${count} available terminal(s)`,
      );
    } finally {
      setDetectingTerminals(false);
    }
  };

  const trimmedToolPaths: ToolPaths = {
    git: toolPaths.git?.trim() || null,
    ssh: toolPaths.ssh?.trim() || null,
    sshKeygen: toolPaths.sshKeygen?.trim() || null,
    sshAdd: toolPaths.sshAdd?.trim() || null,
  };
  const dirtyPaths = JSON.stringify(trimmedToolPaths) !== settingsToolPathsKey;

  const switchProtection = async (mode: ProtectionMode) => {
    if (mode === draft.protectionMode) return;
    if (mode === "read_only") {
      if (countDraftChanges(committed, draft) > 0) {
        setConfirmReadOnlyOpen(true);
        return;
      }
      await enterReadOnly(false);
      return;
    }
    const next = structuredClone(draft);
    next.protectionMode = mode;
    if (mode === "default_fallback" && !next.defaultProfileId) {
      next.defaultProfileId =
        draft.profiles.find((p) => p.enabled)?.id ?? draft.profiles[0]?.id ?? null;
    }
    await commitOrStage({
      nextConfig: next,
      reason:
        mode === "strict"
          ? zh
            ? "切换为严格防串号模式"
            : "Switch to Strict Anti-Mixup mode"
          : zh
            ? "切换为默认账号兜底模式"
            : "Switch to Default Fallback mode",
      forceDiff: true,
    });
  };

  const handleExportFile = async () => {
    try {
      const dateStr = new Date().toISOString().slice(0, 10);
      const defaultName = `sshift-rule-pack-${dateStr}.json`;
      if (isTauriRuntime()) {
        const picked = await pickSaveJsonFile(defaultName, t.settings.exportFile);
        if (!picked) return;
        const savedPath = await api.saveRulePackFile(picked, draft);
        addToast(
          "success",
          zh ? `规则包已导出：${savedPath}` : `Rule pack exported to ${savedPath}`,
        );
      } else {
        const json = await api.exportRulePackJson(draft);
        const blob = new Blob([json], { type: "application/json" });
        const url = URL.createObjectURL(blob);
        const a = document.createElement("a");
        a.href = url;
        a.download = defaultName;
        a.click();
        URL.revokeObjectURL(url);
        addToast("success", zh ? "规则包已下载" : "Rule pack downloaded");
      }
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    }
  };

  const handleCopyJson = async () => {
    try {
      const json = await api.exportRulePackJson(draft);
      const ok = await copyToClipboard(json);
      addToast(
        ok ? "success" : "error",
        ok
          ? zh
            ? "已复制规则包 JSON（不含任何私钥）"
            : "Copied rule pack JSON (zero private keys)"
          : zh
            ? "复制失败，请重试"
            : "Failed to copy to clipboard",
      );
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    }
  };

  const handlePickImportFile = async () => {
    if (importBusy) return;
    const pickSeq = importSeqRef.current;
    try {
      if (isTauriRuntime()) {
        const picked = await pickOpenJsonFile(t.settings.pickJsonFile);
        if (!picked || pickSeq !== importSeqRef.current) return;
        setImportFilePath(picked);
        setImportJson("");
        setImportPlan(null);
        await runParseImport({ rawJson: "", filePath: picked, mode: importModeRef.current });
      } else {
        const input = document.createElement("input");
        input.type = "file";
        input.accept = ".json,application/json";
        input.onchange = async () => {
          const file = input.files?.[0];
          if (!file || pickSeq !== importSeqRef.current) return;
          const txt = await file.text();
          if (pickSeq !== importSeqRef.current) return;
          setImportJson(txt);
          setImportFilePath(file.name);
          setImportPlan(null);
          await runParseImport({ rawJson: txt, filePath: null, mode: importModeRef.current });
        };
        input.click();
      }
    } catch (err) {
      if (pickSeq === importSeqRef.current) {
        addToast("error", parseBackendError(err).message);
      }
    }
  };

  const runParseImport = async (opts?: {
    rawJson?: string;
    filePath?: string | null;
    mode?: RulePackImportMode;
  }) => {
    const raw = opts?.rawJson !== undefined ? opts.rawJson : importJson;
    const fp = opts?.filePath !== undefined ? opts.filePath : importFilePath;
    const mode = opts?.mode ?? importMode;
    if (!raw.trim() && !fp) return;
    const seq = ++importSeqRef.current;
    setImportBusy(true);
    try {
      const plan = await api.previewRulePackImport({
        rawJson: raw.trim() ? raw : null,
        filePath: raw.trim() ? null : fp,
        mode,
        draftConfig: draft,
      });
      if (seq === importSeqRef.current) setImportPlan(plan);
    } catch (err) {
      if (seq === importSeqRef.current) {
        setImportPlan(null);
        addToast("error", parseBackendError(err).message);
      }
    } finally {
      if (seq === importSeqRef.current) setImportBusy(false);
    }
  };

  const importedHostDelta = importPlan
    ? importMode === "replace"
      ? (importPlan.nextConfig.sshHosts?.length ?? 0)
      : (() => {
          const existingIds = new Set((draft.sshHosts ?? []).map((h) => h.id));
          return (importPlan.nextConfig.sshHosts ?? []).filter((h) => !existingIds.has(h.id))
            .length;
        })()
    : 0;

  const handleConfirmImportDiff = async () => {
    if (!importPlan || importBusy) return;
    if (isReadOnly) {
      addToast("warning", readOnlyTip);
      return;
    }
    setImportOpen(false);
    const hostSuffixZh = importedHostDelta > 0 ? `、${importedHostDelta} 台 SSH 主机` : "";
    const hostSuffixEn =
      importedHostDelta > 0 ? `, ${importedHostDelta} SSH host(s)` : "";
    await openDiffPreview({
      config: importPlan.nextConfig,
      reason:
        importMode === "merge"
          ? zh
            ? `导入规则包（合并 ${importPlan.addedProfiles.length} 个账号${hostSuffixZh}）`
            : `Import rule pack (merge ${importPlan.addedProfiles.length} profile(s)${hostSuffixEn})`
          : zh
            ? `导入规则包（替换为 ${importPlan.totalInPack} 个账号${hostSuffixZh}）`
            : `Import rule pack (replace with ${importPlan.totalInPack} profile(s)${hostSuffixEn})`,
      forced: true,
    });
  };

  const protectionModes: Array<{
    id: ProtectionMode;
    title: string;
    desc: string;
    tone: "success" | "warning" | "neutral";
  }> = [
    {
      id: "strict",
      title: t.protection.strict,
      desc: t.protection.strictDesc,
      tone: "success",
    },
    {
      id: "default_fallback",
      title: t.protection.fallback,
      desc: t.protection.fallbackDesc,
      tone: "warning",
    },
    {
      id: "read_only",
      title: t.protection.readOnly,
      desc: t.protection.readOnlyDesc,
      tone: "neutral",
    },
  ];

  return (
    <div className="space-y-6">
      {/* Page Header */}
      <div>
        <h1 className="text-[21px] font-semibold tracking-[-0.025em]">{t.settings.title}</h1>
        <p className="mt-0.5 text-[12.5px] text-muted-foreground">{t.settings.subtitle}</p>
      </div>

      {/* Group 1: Appearance & Language (macOS Inset Grouped List) */}
      <InsetGroup title={t.settings.appearance}>
        <InsetRow
          title={t.settings.theme}
          description={
            zh ? "自动适配 macOS / Windows 浅色与暗黑外观" : "Adapts automatically to your OS appearance"
          }
        >
          <SegmentedControl<ThemeMode>
            value={settings.theme}
            onChange={(theme) => applyImmediate({ theme })}
            options={[
              { value: "system", label: t.settings.themeSystem, icon: Monitor },
              { value: "light", label: t.settings.themeLight, icon: Sun },
              { value: "dark", label: t.settings.themeDark, icon: Moon },
            ]}
          />
        </InsetRow>

        <InsetRow
          title={t.settings.language}
          description={
            zh ? "同时应用于主窗口界面与系统托盘菜单" : "Applies to both main window and system tray menu"
          }
        >
          <SegmentedControl<LanguageMode>
            value={settings.language}
            onChange={(language) => applyImmediate({ language })}
            options={[
              { value: "system", label: t.settings.langSystem },
              { value: "zh_cn", label: t.settings.langZh },
              { value: "en", label: t.settings.langEn },
            ]}
          />
        </InsetRow>
      </InsetGroup>

      {/* Group 2: 3-Tier Anti-Mixup Protection Mode */}
      <InsetGroup
        title={t.dashboard.protectionTitle}
        action={
          <span className="text-[11px] text-muted-foreground/80">
            {t.dashboard.protectionHint}
          </span>
        }
      >
        <div className="grid divide-y divide-border md:grid-cols-3 md:divide-x md:divide-y-0">
          {protectionModes.map((m) => {
            const active = draft.protectionMode === m.id;
            return (
              <button
                key={m.id}
                type="button"
                onClick={() => void switchProtection(m.id)}
                className={cn(
                  "flex flex-col items-start px-4 py-3.5 text-left transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring",
                  active ? "bg-muted/75" : "hover:bg-accent/55",
                )}
              >
                <div className="flex w-full items-center justify-between gap-2">
                  <span className="flex items-center gap-2 text-[12.5px] font-medium text-foreground">
                    <StatusDot tone={m.tone} />
                    <span>{m.title}</span>
                  </span>
                  <span
                    className={cn(
                      "flex h-4 w-4 items-center justify-center rounded-full border transition-colors",
                      active
                        ? "border-primary bg-primary text-primary-foreground"
                        : "border-input",
                    )}
                  >
                    {active && <Check className="h-2.5 w-2.5 stroke-[3]" />}
                  </span>
                </div>
                <p className="mt-1.5 text-[11.5px] leading-relaxed text-muted-foreground">
                  {m.desc}
                </p>
              </button>
            );
          })}
        </div>

        {draft.protectionMode === "default_fallback" &&
          draft.profiles.length > 0 &&
          (() => {
            const effectiveFallback = effectiveDefaultFallbackProfile(draft);
            const hasEnabledProfile = draft.profiles.some((p) => p.enabled);
            return (
              <InsetRow title={t.dashboard.defaultFallbackProfile}>
                <Select
                  className="w-[260px]"
                  disabled={isReadOnly || !hasEnabledProfile}
                  value={effectiveFallback?.id ?? ""}
                  onChange={(e) => {
                    const next = structuredClone(draft);
                    next.defaultProfileId = e.target.value || null;
                    void commitOrStage({
                      nextConfig: next,
                      reason: zh ? "更换全局兜底默认账号" : "Change default fallback profile",
                      forceDiff: true,
                    });
                  }}
                >
                  {!hasEnabledProfile && (
                    <option value="">
                      {zh ? "无已启用账号" : "No enabled profile"}
                    </option>
                  )}
                  {[...draft.profiles]
                    .sort((a, b) => Number(b.enabled) - Number(a.enabled))
                    .map((p) => (
                      <option key={p.id} value={p.id} disabled={!p.enabled}>
                        {p.name} ({p.gitUserEmail})
                        {!p.enabled ? (zh ? " · 已停用" : " · disabled") : ""}
                      </option>
                    ))}
                </Select>
              </InsetRow>
            );
          })()}
      </InsetGroup>

      {/* Group 3: Window Lifecycle & Write Policy */}
      <InsetGroup title={zh ? "窗口与写入策略" : "Behavior & Write Policy"}>
        <InsetRow
          title={t.settings.closeBehavior}
          description={
            settings.closeBehavior === "tray"
              ? t.settings.closeTrayDesc
              : t.settings.closeExitDesc
          }
          badge={
            settings.closeBehavior === "tray" ? (
              <Badge variant="outline">{t.common.recommended}</Badge>
            ) : undefined
          }
        >
          <SegmentedControl<CloseBehavior>
            value={settings.closeBehavior}
            onChange={(closeBehavior) => applyImmediate({ closeBehavior })}
            options={[
              { value: "tray", label: t.settings.closeTrayTitle },
              { value: "exit", label: t.settings.closeExitTitle },
            ]}
          />
        </InsetRow>

        <InsetRow
          title={t.settings.writeMode}
          description={
            settings.writeMode === "compromise"
              ? t.settings.writeCompromiseDesc
              : t.settings.writeDraftDesc
          }
          badge={
            settings.writeMode === "compromise" ? (
              <Badge variant="outline">{t.common.recommended}</Badge>
            ) : undefined
          }
        >
          <SegmentedControl<WriteMode>
            value={settings.writeMode}
            onChange={(writeMode) => {
              if (writeMode === settings.writeMode) return;
              if (
                writeMode === "compromise" &&
                settings.writeMode === "draft" &&
                pendingDraftCount > 0
              ) {
                setConfirmCompromiseOpen(true);
                return;
              }
              applyImmediate({ writeMode });
            }}
            options={[
              { value: "compromise", label: t.settings.writeCompromiseTitle },
              { value: "draft", label: t.settings.writeDraftTitle },
            ]}
          />
        </InsetRow>

        <InsetRow
          icon={<Terminal className="h-4 w-4" />}
          title={zh ? "默认终端应用" : "Preferred Terminal"}
          description={
            zh
              ? "用于 SSH 主机一键连接、系统托盘快捷连接、本地仓库与智能 Clone 打开终端（仅显示本机已检测到的终端）"
              : "Used by SSH Host connect, tray quick-connect, Local Repos, and Smart Clone (auto-detected on this machine)"
          }
        >
          <div className="flex items-center gap-2">
            <Select
              className="w-[210px] text-[12px]"
              value={settings.preferredTerminal ?? ""}
              onChange={(e) =>
                applyImmediate({ preferredTerminal: e.target.value || null })
              }
            >
              <option value="">{zh ? "自动（系统默认终端）" : "Auto (System Default)"}</option>
              {installedTerminals.map((term) => (
                <option key={term.id} value={term.id}>
                  {term.name}
                </option>
              ))}
              {settings.preferredTerminal &&
                !installedTerminals.some((t) => t.id === settings.preferredTerminal) && (
                  <option value={settings.preferredTerminal}>
                    {settings.preferredTerminal} ({zh ? "未检测到" : "not detected"})
                  </option>
                )}
            </Select>
            <Button
              variant="ghost"
              size="icon-sm"
              disabled={detectingTerminals}
              title={zh ? "重新检测本机终端" : "Re-detect installed terminals"}
              aria-label={zh ? "重新检测本机终端" : "Re-detect installed terminals"}
              onClick={() => void handleRedetectTerminals()}
            >
              <RefreshCw className={cn("h-3.5 w-3.5", detectingTerminals && "animate-spin")} />
            </Button>
          </div>
        </InsetRow>
      </InsetGroup>

      {/* Group 4: JSON Rule Pack Import / Export */}
      <InsetGroup title={t.settings.rulePack}>
        <InsetRow
          icon={<FileJson2 className="h-4 w-4" />}
          title={zh ? "账号模板与路由规则包（JSON）" : "Profile Templates & Routing Rules (JSON)"}
          description={t.settings.rulePackDesc}
          badge={
            <Badge variant="success">
              <ShieldCheck className="h-3 w-3" />
              {zh ? "零私钥" : "No Private Keys"}
            </Badge>
          }
        >
          <div className="flex flex-wrap items-center gap-2">
            <Button variant="outline" size="sm" onClick={() => void handleCopyJson()}>
              <Copy className="h-3.5 w-3.5" />
              {t.settings.copyJson}
            </Button>
            <Button variant="outline" size="sm" onClick={() => void handleExportFile()}>
              <Download className="h-3.5 w-3.5" />
              {t.settings.exportFile}
            </Button>
            <Button
              size="sm"
              disabled={isReadOnly}
              title={isReadOnly ? readOnlyTip : undefined}
              onClick={() => {
                importSeqRef.current++;
                setImportBusy(false);
                setImportMode("merge");
                setImportJson("");
                setImportFilePath(null);
                setImportPlan(null);
                setImportOpen(true);
              }}
            >
              <Upload className="h-3.5 w-3.5" />
              {t.settings.importPack}
            </Button>
          </div>
        </InsetRow>
      </InsetGroup>

      {/* Group 5: Tool Binary Paths */}
      <InsetGroup
        title={t.settings.toolPaths}
        description={t.settings.toolPathsHint}
        action={
          dirtyPaths ? (
            <Button
              size="xs"
              disabled={savingPaths}
              onClick={async () => {
                setSavingPaths(true);
                try {
                  const ok = await saveSettings({ toolPaths: trimmedToolPaths });
                  if (ok) {
                    setToolPaths(trimmedToolPaths);
                    await loadBootstrap({ preserveDraft: true });
                  }
                } finally {
                  setSavingPaths(false);
                }
              }}
            >
              <Save className="h-3 w-3" />
              {savingPaths ? t.common.loading : t.settings.saveSettings}
            </Button>
          ) : undefined
        }
      >
        <div className="grid gap-3.5 p-4 sm:grid-cols-2">
          {(
            [
              { key: "git", label: "git", ph: "/usr/bin/git" },
              { key: "ssh", label: "ssh", ph: "/usr/bin/ssh" },
              { key: "sshKeygen", label: "ssh-keygen", ph: "/usr/bin/ssh-keygen" },
              { key: "sshAdd", label: "ssh-add", ph: "/usr/bin/ssh-add" },
            ] as const
          ).map((item) => (
            <div key={item.key}>
              <Label className="font-mono text-[11px]">{item.label}</Label>
              <Input
                className="font-mono text-[12px]"
                value={toolPaths[item.key] ?? ""}
                placeholder={item.ph}
                onChange={(e) =>
                  setToolPaths((prev) => ({
                    ...prev,
                    [item.key]: e.target.value === "" ? null : e.target.value,
                  }))
                }
              />
            </div>
          ))}
        </div>
      </InsetGroup>

      {/* Group 6: Software Updates */}
      <InsetGroup
        title={zh ? "软件更新" : "Software Updates"}
        action={
          <button
            type="button"
            onClick={() =>
              void openExternalUrl(RELEASES_URL).catch((err) =>
                addToast("error", parseBackendError(err).message),
              )
            }
            className="inline-flex items-center gap-1 text-[11px] text-muted-foreground transition-colors hover:text-foreground cursor-pointer"
          >
            <span>GitHub Releases</span>
            <ExternalLink className="h-3 w-3" />
          </button>
        }
      >
        <InsetRow
          icon={<SshiftLogo size={20} />}
          title={`SSHift v${displayVersion}`}
          badge={
            updateStatus === "available" && availableVersion ? (
              <Badge variant="success">
                {zh ? `发现 v${availableVersion}` : `v${availableVersion} available`}
              </Badge>
            ) : updateStatus === "error" ? (
              <Badge variant="destructive">
                {updateErrorPhase === "download"
                  ? zh
                    ? "下载失败"
                    : "Download failed"
                  : updateErrorPhase === "install"
                    ? zh
                      ? "安装失败"
                      : "Install failed"
                    : zh
                      ? "检查失败"
                      : "Check failed"}
              </Badge>
            ) : updateStatus === "up_to_date" ? (
              <Badge variant="outline">{zh ? "已是最新" : "Up to date"}</Badge>
            ) : updaterConfigured === false && isTauriRuntime() ? (
              <Badge variant="warning">{zh ? "待配置公钥" : "Public key missing"}</Badge>
            ) : undefined
          }
          description={
            updateStatus === "checking"
              ? zh
                ? "正在从 GitHub Releases 检查最新版本..."
                : "Checking GitHub Releases for updates..."
              : updateStatus === "downloading"
                ? zh
                  ? `正在下载 v${availableVersion}：${formatDownloadBytes(downloadedBytes)}${totalBytes ? ` / ${formatDownloadBytes(totalBytes)}（${downloadPct}%）` : ""}`
                  : `Downloading v${availableVersion}: ${formatDownloadBytes(downloadedBytes)}${totalBytes ? ` / ${formatDownloadBytes(totalBytes)} (${downloadPct}%)` : ""}`
                : updateStatus === "installing"
                  ? zh
                    ? "校验并安装更新包，即将自动重启 SSHift..."
                    : "Verifying and installing update, restarting SSHift..."
                  : updateStatus === "available" && availableVersion
                    ? zh
                      ? `新版本 v${availableVersion} 已通过 GitHub Releases 发布，下载校验后将自动替换并重启`
                      : `Version v${availableVersion} is ready to download, verify, and install.`
                    : updateStatus === "error"
                      ? (
                          <span className="text-red-600 dark:text-red-400">
                            {updateError ||
                              (zh
                                ? "检查更新失败，请稍后重试"
                                : "Failed to check for updates. Please try again.")}
                          </span>
                        )
                      : updateError
                        ? updateError
                        : updateCheckedAt
                          ? zh
                            ? `上次检查：${formatTime(updateCheckedAt, zh)}`
                            : `Last checked: ${formatTime(updateCheckedAt, zh)}`
                          : zh
                            ? "支持签名校验的应用内版本检测、下载替换与重启"
                            : "Check, verify signature, download, and install releases directly in-app"
          }
        >
          <div className="flex flex-wrap items-center gap-2">
            {availableVersion &&
            (updateStatus === "available" ||
              updateStatus === "downloading" ||
              updateStatus === "installing") ? (
              <Button
                size="sm"
                disabled={updateBusy}
                onClick={() => void installUpdate({ zh })}
              >
                <Download className="h-3.5 w-3.5" />
                {updateStatus === "downloading"
                  ? downloadPct !== null
                    ? `${downloadPct}%`
                    : zh
                      ? "下载中..."
                      : "Downloading..."
                  : updateStatus === "installing"
                    ? zh
                      ? "正在重启..."
                      : "Restarting..."
                    : zh
                      ? `更新到 v${availableVersion}`
                      : `Update to v${availableVersion}`}
              </Button>
            ) : updateStatus === "error" &&
              (updateErrorPhase === "download" || updateErrorPhase === "install") &&
              availableVersion &&
              hasPendingUpdate ? (
              <>
                <Button
                  size="sm"
                  disabled={updateBusy}
                  onClick={() => void installUpdate({ zh })}
                >
                  <Download className="h-3.5 w-3.5" />
                  {zh ? `重试更新 v${availableVersion}` : `Retry v${availableVersion}`}
                </Button>
                <Button
                  variant="outline"
                  size="sm"
                  disabled={updateBusy}
                  onClick={() => void checkForUpdates({ silent: false, zh })}
                >
                  <RefreshCw className="h-3.5 w-3.5" />
                  {zh ? "重新检查" : "Re-check"}
                </Button>
              </>
            ) : (
              <Button
                variant="outline"
                size="sm"
                disabled={updateBusy}
                onClick={() => void checkForUpdates({ silent: false, zh })}
              >
                <RefreshCw className={cn("h-3.5 w-3.5", updateStatus === "checking" && "animate-spin")} />
                {updateStatus === "checking"
                  ? zh
                    ? "检查中..."
                    : "Checking..."
                  : zh
                    ? "检查更新"
                    : "Check for Updates"}
              </Button>
            )}
          </div>
        </InsetRow>

        {(updateStatus === "downloading" || updateStatus === "installing") && (
          <div className="px-4 py-2.5 bg-muted/35">
            <div className="h-1.5 w-full overflow-hidden rounded-full bg-black/[0.08] dark:bg-white/[0.12]">
              <div
                className={cn(
                  "h-full rounded-full bg-emerald-500 transition-[width] duration-150",
                  downloadPct === null && updateStatus === "downloading" && "w-1/3 animate-pulse",
                )}
                style={
                  updateStatus === "installing"
                    ? { width: "100%" }
                    : downloadPct !== null
                      ? { width: `${downloadPct}%` }
                      : undefined
                }
              />
            </div>
          </div>
        )}

        {availableVersion &&
          releaseNotes &&
          (hasPendingUpdate ||
            updateStatus === "available" ||
            updateStatus === "downloading" ||
            updateStatus === "installing") && (
          <div className="px-4 py-3 bg-muted/25 space-y-1.5">
            <div className="text-[11px] font-medium text-muted-foreground">
              {zh ? `v${availableVersion} 更新说明` : `Release notes for v${availableVersion}`}
            </div>
            <pre className="max-h-40 overflow-y-auto whitespace-pre-wrap break-words font-sans text-[12px] leading-relaxed text-foreground/85">
              {releaseNotes}
            </pre>
          </div>
        )}

        <InsetRow
          title={zh ? "启动时静默检查更新" : "Check for updates on launch"}
          description={
            zh
              ? "仅在发现新版本时于侧边栏「设置」旁轻提示，离线或访问失败时静默忽略"
              : "Shows a discreet badge next to Settings only when a newer release exists; ignores network failures quietly"
          }
        >
          <Switch
            checked={settings.autoCheckUpdates}
            onCheckedChange={(autoCheckUpdates) => applyImmediate({ autoCheckUpdates })}
            aria-label={zh ? "启动时静默检查更新" : "Check for updates on launch"}
          />
        </InsetRow>
      </InsetGroup>

      {/* Group 7: Onboarding */}
      <InsetGroup title={t.settings.onboarding}>
        <InsetRow
          icon={<Compass className="h-4 w-4" />}
          title={t.settings.rerunWizard}
          description={t.settings.rerunWizardDesc}
        >
          <Button
            variant="outline"
            size="sm"
            onClick={() => {
              setShowWizard(true);
              void loadBootstrap({ preserveDraft: true });
            }}
          >
            {zh ? "打开向导" : "Open Wizard"}
          </Button>
        </InsetRow>
      </InsetGroup>

      {/* Discreet signature footer */}
      <div className="flex items-center justify-center gap-2 pt-2 text-[11px] text-muted-foreground/75">
        <SshiftLogo size={15} />
        <span>{`SSHift v${displayVersion} · ${t.settings.aboutPrivacy}`}</span>
      </div>

      {/* Confirm discarding staged draft changes when entering read-only mode */}
      <Modal
        open={confirmReadOnlyOpen}
        onClose={enteringReadOnly ? undefined : () => setConfirmReadOnlyOpen(false)}
        title={zh ? "切换为只读观察模式" : "Switch to Read-Only Mode"}
        widthClass="max-w-md"
        footer={
          <>
            <span />
            <div className="flex items-center gap-2">
              <Button
                variant="outline"
                size="sm"
                disabled={enteringReadOnly}
                onClick={() => setConfirmReadOnlyOpen(false)}
              >
                {t.common.cancel}
              </Button>
              <Button
                variant="destructive"
                size="sm"
                disabled={enteringReadOnly}
                onClick={async () => {
                  setEnteringReadOnly(true);
                  try {
                    await enterReadOnly(false);
                    setConfirmReadOnlyOpen(false);
                  } finally {
                    setEnteringReadOnly(false);
                  }
                }}
              >
                {enteringReadOnly
                  ? t.common.loading
                  : zh
                    ? "放弃草稿并切换"
                    : "Discard & Switch"}
              </Button>
            </div>
          </>
        }
      >
        <p className="text-[12.5px] leading-relaxed text-muted-foreground">
          {zh
            ? `当前有 ${pendingDraftCount} 项尚未应用的草稿变更。切换为只读观察模式会放弃这些暂存草稿，确定继续吗？`
            : `You have ${pendingDraftCount} staged draft change(s) that have not been applied. Switching to Read-Only mode will discard them. Continue?`}
        </p>
      </Modal>

      {/* Confirm handling pending drafts when switching Draft Mode -> Compromise Mode */}
      <Modal
        open={confirmCompromiseOpen}
        onClose={switchingCompromise ? undefined : () => setConfirmCompromiseOpen(false)}
        title={zh ? "存在未应用的草稿变更" : "Unapplied Draft Changes"}
        widthClass="max-w-md"
        footer={
          <div className="flex w-full flex-wrap items-center justify-between gap-2">
            <Button
              variant="destructive"
              size="sm"
              disabled={switchingCompromise}
              onClick={async () => {
                setSwitchingCompromise(true);
                try {
                  await discardDraft();
                  await saveSettings({ writeMode: "compromise" });
                  setConfirmCompromiseOpen(false);
                } finally {
                  setSwitchingCompromise(false);
                }
              }}
            >
              {zh ? "放弃草稿并切换" : "Discard & Switch"}
            </Button>
            <div className="flex items-center gap-2">
              <Button
                variant="outline"
                size="sm"
                disabled={switchingCompromise}
                onClick={() => setConfirmCompromiseOpen(false)}
              >
                {t.common.cancel}
              </Button>
              <Button
                size="sm"
                disabled={switchingCompromise}
                onClick={() => {
                  setConfirmCompromiseOpen(false);
                  void openDiffPreview({
                    onApplied: () => {
                      void saveSettings({ writeMode: "compromise" });
                    },
                  });
                }}
              >
                {zh ? "先预览并应用草稿" : "Review & Apply"}
              </Button>
            </div>
          </div>
        }
      >
        <p className="text-[12.5px] leading-relaxed text-muted-foreground">
          {zh
            ? `当前有 ${pendingDraftCount} 项尚未写入磁盘的暂存草稿。切换为即时生效模式前，请先应用或放弃这些草稿，以免后续操作意外合并写入。`
            : `You have ${pendingDraftCount} staged draft change(s) not yet applied. Apply or discard them before switching to Instant mode so they are not merged unexpectedly on your next edit.`}
        </p>
      </Modal>

      {/* Rule Pack Import Modal */}
      <Modal
        open={importOpen}
        onClose={importBusy ? undefined : closeImportModal}
        title={t.settings.importModalTitle}
        subtitle={t.settings.importModalSub}
        badge={<Badge variant="warning">{t.diffModal.forcedTag}</Badge>}
        widthClass="max-w-2xl"
        footer={
          <>
            <span className="truncate font-mono text-[11px] text-muted-foreground max-w-[300px]">
              {importFilePath ? importFilePath : ""}
            </span>
            <div className="flex items-center gap-2 shrink-0">
              <Button
                variant="outline"
                size="sm"
                disabled={importBusy}
                onClick={closeImportModal}
              >
                {t.common.cancel}
              </Button>
              {importPlan ? (
                <Button
                  size="sm"
                  disabled={importBusy}
                  onClick={() => void handleConfirmImportDiff()}
                >
                  {t.settings.confirmImportDiff}
                </Button>
              ) : (
                <Button
                  size="sm"
                  disabled={importBusy || (!importJson.trim() && !importFilePath)}
                  onClick={() => void runParseImport()}
                >
                  {importBusy ? t.common.loading : t.settings.previewImport}
                </Button>
              )}
            </div>
          </>
        }
      >
        <div className="space-y-4">
          <div className="space-y-1">
            <SegmentedControl<RulePackImportMode>
              fullWidth
              value={importMode}
              onChange={(mode) => {
                if (mode === importMode) return;
                importSeqRef.current++;
                setImportBusy(false);
                setImportMode(mode);
                setImportPlan(null);
                if (importJson.trim() || importFilePath) {
                  void runParseImport({ mode });
                }
              }}
              options={[
                { value: "merge", label: zh ? "合并导入（保留现有账号）" : "Merge (keep existing)" },
                { value: "replace", label: zh ? "覆盖替换（替换为包内账号）" : "Replace existing" },
              ]}
            />
            <p className="px-0.5 text-[11px] text-muted-foreground">
              {importMode === "merge" ? t.settings.importModeMerge : t.settings.importModeReplace}
            </p>
          </div>

          <div className="flex items-center justify-between gap-2">
            <Button
              variant="outline"
              size="sm"
              disabled={importBusy}
              onClick={() => void handlePickImportFile()}
            >
              <FolderOpen className="h-3.5 w-3.5" />
              {t.settings.pickJsonFile}
            </Button>
            {importFilePath && (
              <span className="truncate font-mono text-[11px] text-muted-foreground max-w-[360px]" title={importFilePath}>
                {importFilePath}
              </span>
            )}
          </div>

          <textarea
            value={importJson}
            disabled={importBusy}
            onChange={(e) => {
              importSeqRef.current++;
              setImportBusy(false);
              setImportJson(e.target.value);
              if (e.target.value.trim()) setImportFilePath(null);
              setImportPlan(null);
            }}
            placeholder={t.settings.pasteJsonPh}
            rows={7}
            className="w-full rounded-[8px] border border-input bg-card p-3 font-mono text-[11.5px] text-foreground placeholder:text-muted-foreground/60 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-60"
          />

          {importPlan && (
            <div className="rounded-[9px] border border-emerald-500/30 bg-emerald-500/[0.06] p-3.5 space-y-2 text-[12px]">
              <div className="flex flex-wrap items-center justify-between gap-2 font-semibold text-emerald-800 dark:text-emerald-300">
                <span className="flex items-center gap-1.5">
                  <CheckCircle2 className="h-4 w-4" />
                  {zh ? `SSHift 规则包（v${importPlan.packAppVersion}）` : `SSHift Rule Pack (v${importPlan.packAppVersion})`}
                </span>
                <span className="font-mono text-[10.5px] font-normal tabular-nums text-muted-foreground">
                  {formatTime(importPlan.packExportedAt, zh)}
                </span>
              </div>
              <div className="flex flex-wrap gap-2 text-[11.5px]">
                <Badge variant="success">
                  {t.settings.importSummaryAdded}: {importPlan.addedProfiles.length}
                </Badge>
                {importPlan.skippedProfiles.length > 0 && (
                  <Badge variant="outline">
                    {t.settings.importSummarySkipped}: {importPlan.skippedProfiles.length}
                  </Badge>
                )}
                {importPlan.renamedProfiles.length > 0 && (
                  <Badge variant="warning" className="whitespace-normal break-all text-left">
                    {t.settings.importSummaryRenamed}: {importPlan.renamedProfiles.join(", ")}
                  </Badge>
                )}
                {importPlan.addedCustomRules > 0 && (
                  <Badge variant="info">
                    {t.settings.importSummaryRules}: {importPlan.addedCustomRules}
                  </Badge>
                )}
                {importedHostDelta > 0 && (
                  <Badge variant="info">
                    {zh ? "SSH 主机" : "SSH Hosts"}: {importMode === "merge" ? `+${importedHostDelta}` : importedHostDelta}
                  </Badge>
                )}
              </div>
              {importPlan.addedProfiles.length > 0 && (
                <div className="text-[11px] text-muted-foreground">
                  {importPlan.addedProfiles.join(" · ")}
                </div>
              )}
            </div>
          )}
        </div>
      </Modal>
    </div>
  );
}
