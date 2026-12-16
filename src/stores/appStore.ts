import { create } from "zustand";
import { dictionaries, resolveLocale, type Dict, type Locale } from "@/lib/i18n";
import { api } from "@/lib/ipc";
import { parseBackendError, uid } from "@/lib/utils";
import type {
  AppSettings,
  DiffPreview,
  DiscoveredSshHost,
  DiscoveryReport,
  EnvironmentHealth,
  FileHashes,
  GitIncludeRule,
  InstalledTerminal,
  KeyPurpose,
  ManagedConfig,
  NavPage,
  RepoFilterState,
  ScanReposResult,
  SshKeyMeta,
  SshTestResult,
  StripInstructions,
  ValidationIssue,
} from "@/types/models";

export interface ToastItem {
  id: string;
  kind: "success" | "error" | "info" | "warning";
  message: string;
}

export interface PendingDiffDialog {
  draftConfig: ManagedConfig;
  reason: string;
  forced: boolean;
  strip?: StripInstructions | null;
  completeOnboarding?: boolean;
  preview: DiffPreview;
  externalConflictPath?: string | null;
  onApplied?: () => void;
}

interface AppStoreState {
  loading: boolean;
  bootstrapped: boolean;
  bootstrapError: string | null;
  page: NavPage;
  showWizard: boolean;

  health: EnvironmentHealth | null;
  discovery: DiscoveryReport | null;
  committedConfig: ManagedConfig;
  draftConfig: ManagedConfig;
  settings: AppSettings;
  keys: SshKeyMeta[];
  compiledRules: GitIncludeRule[];
  externalRules: GitIncludeRule[];
  externalHosts: DiscoveredSshHost[];
  issues: ValidationIssue[];
  baseHashes: FileHashes;
  lastTests: Record<string, SshTestResult>;
  installedTerminals: InstalledTerminal[];
  terminalsLoaded: boolean;
  systemLocale: string;

  testingEndpoints: Record<string, boolean>;
  testingHosts: Record<string, boolean>;
  testingAll: boolean;
  applying: boolean;
  pendingDiff: PendingDiffDialog | null;
  toasts: ToastItem[];

  // Phase 2 & 3 UI modals / quick-jump state
  scanResult: ScanReposResult | null;
  scanningRepos: boolean;
  scanError: string | null;
  repoFilter: RepoFilterState;
  showCloneModal: boolean;
  cloneInitialUrl: string;
  showSshHostsDrawer: boolean;
  pendingFocusHostId: string | null;
  pendingHostKeyPrefill: { keyId: string; keyPath: string; suggestedName?: string } | null;
  pendingConfigTab: "diff" | "viewer" | "snapshots" | null;
  pendingFocusKeyId: string | null;
  pendingFocusProfileId: string | null;

  // Actions
  setPage: (page: NavPage) => void;
  setShowWizard: (show: boolean) => void;
  setShowCloneModal: (show: boolean, initialUrl?: string) => void;
  openSshHostsDrawer: (opts?: {
    focusHostId?: string;
    createWithKey?: { keyId: string; keyPath: string; suggestedName?: string };
  }) => void;
  closeSshHostsDrawer: () => void;
  consumePendingSshHostAction: () => {
    focusHostId: string | null;
    createWithKey: { keyId: string; keyPath: string; suggestedName?: string } | null;
  };
  setKeyPurpose: (keyId: string, purpose: KeyPurpose | null) => Promise<boolean>;
  testSshHost: (hostId: string) => Promise<SshTestResult | null>;
  navigateToConfigTab: (tab: "diff" | "viewer" | "snapshots") => void;
  consumePendingConfigTab: () => "diff" | "viewer" | "snapshots" | null;
  navigateToKey: (keyId: string) => void;
  consumePendingFocusKey: () => string | null;
  navigateToProfile: (profileId: string) => void;
  consumePendingFocusProfile: () => string | null;
  setRepoFilter: (patch: Partial<RepoFilterState>) => void;
  navigateToRepos: (patch?: Partial<RepoFilterState>) => void;
  scanRepos: (opts?: { roots?: string[]; maxDepth?: number }) => Promise<ScanReposResult | null>;
  addToast: (kind: ToastItem["kind"], message: string) => void;
  removeToast: (id: string) => void;

  loadBootstrap: (opts?: { preserveDraft?: boolean }) => Promise<void>;
  loadInstalledTerminals: (force?: boolean) => Promise<void>;
  refreshKeys: () => Promise<void>;

  /** Mutate draft config directly (used in full draft mode or previewing) */
  setDraftConfig: (next: ManagedConfig) => Promise<void>;
  discardDraft: () => Promise<void>;

  /**
   * Smart mutation entrypoint respecting the Compromise vs Full Draft write mode:
   * - If `forceDiff` is true (import, delete profile, switch protection mode, key rotation) -> ALWAYS open Diff modal.
   * - If settings.writeMode === 'compromise' -> apply immediately with automatic snapshot backup (unless errors/conflict).
   * - If settings.writeMode === 'draft' -> stage into draftConfig and update pending pill.
   */
  commitOrStage: (opts: {
    nextConfig: ManagedConfig;
    reason: string;
    forceDiff?: boolean;
    strip?: StripInstructions | null;
    completeOnboarding?: boolean;
  }) => Promise<boolean>;

  openDiffPreview: (opts?: {
    config?: ManagedConfig;
    reason?: string;
    forced?: boolean;
    strip?: StripInstructions | null;
    completeOnboarding?: boolean;
    onApplied?: () => void;
  }) => Promise<void>;
  closeDiffPreview: () => void;
  confirmPendingApply: () => Promise<boolean>;

  enterReadOnly: (completeOnboarding: boolean) => Promise<void>;
  saveSettings: (patch: Partial<AppSettings>, opts?: { silentToast?: boolean }) => Promise<boolean>;

  testEndpoint: (profileId: string, endpointId: string, targetHost: string) => Promise<SshTestResult | null>;
  testAllEndpoints: () => Promise<void>;
}

const emptyConfig: ManagedConfig = {
  protectionMode: "strict",
  defaultProfileId: null,
  profiles: [],
  customRules: [],
  managedProfileIds: [],
  disabledRuleConditions: [],
  ruleOrder: [],
  sshHosts: [],
  keyPurposes: {},
};

function normalizeConfig(cfg: ManagedConfig): ManagedConfig {
  return {
    ...cfg,
    sshHosts: cfg.sshHosts ?? [],
    keyPurposes: cfg.keyPurposes ?? {},
  };
}

const defaultSettings: AppSettings = {
  theme: "system",
  language: "system",
  closeBehavior: "tray",
  writeMode: "compromise",
  toolPaths: { git: null, ssh: null, sshKeygen: null, sshAdd: null },
  onboardingCompleted: false,
  scanRoots: [],
  scanMaxDepth: 4,
  autoCheckUpdates: true,
  preferredTerminal: null,
};

const defaultRepoFilter: RepoFilterState = {
  mode: "all",
  profileId: "",
  keyId: "",
  rootDir: "",
  query: "",
};

let scanReposSeq = 0;
let bootstrapSeq = 0;
let draftPreviewSeq = 0;
let refreshKeysSeq = 0;
let diffPreviewSeq = 0;
let settingsSaveQueue: Promise<void> = Promise.resolve();

export function countDraftChanges(committed: ManagedConfig, draft: ManagedConfig): number {
  let count = 0;
  if (committed.protectionMode !== draft.protectionMode) count++;
  if (committed.defaultProfileId !== draft.defaultProfileId) count++;
  const cMap = new Map(committed.profiles.map((p) => [p.id, JSON.stringify(p)]));
  const dMap = new Map(draft.profiles.map((p) => [p.id, JSON.stringify(p)]));
  for (const [id, v] of dMap) {
    if (cMap.get(id) !== v) count++;
  }
  for (const id of cMap.keys()) {
    if (!dMap.has(id)) count++;
  }
  if (JSON.stringify(committed.customRules) !== JSON.stringify(draft.customRules)) count++;
  if (
    JSON.stringify(committed.disabledRuleConditions) !==
    JSON.stringify(draft.disabledRuleConditions)
  ) {
    count++;
  }
  if (JSON.stringify(committed.ruleOrder) !== JSON.stringify(draft.ruleOrder)) {
    count++;
  }
  const cHosts = new Map((committed.sshHosts ?? []).map((h) => [h.id, JSON.stringify(h)]));
  const dHosts = new Map((draft.sshHosts ?? []).map((h) => [h.id, JSON.stringify(h)]));
  for (const [id, v] of dHosts) {
    if (cHosts.get(id) !== v) count++;
  }
  for (const id of cHosts.keys()) {
    if (!dHosts.has(id)) count++;
  }
  return count;
}

export const useAppStore = create<AppStoreState>((set, get) => ({
  loading: true,
  bootstrapped: false,
  bootstrapError: null,
  page: "dashboard",
  showWizard: false,

  health: null,
  discovery: null,
  committedConfig: emptyConfig,
  draftConfig: emptyConfig,
  settings: defaultSettings,
  keys: [],
  compiledRules: [],
  externalRules: [],
  externalHosts: [],
  issues: [],
  baseHashes: { files: {} },
  lastTests: {},
  installedTerminals: [],
  terminalsLoaded: false,
  systemLocale: typeof navigator !== "undefined" ? navigator.language : "zh-CN",

  testingEndpoints: {},
  testingHosts: {},
  testingAll: false,
  applying: false,
  pendingDiff: null,
  toasts: [],

  scanResult: null,
  scanningRepos: false,
  scanError: null,
  repoFilter: { ...defaultRepoFilter },
  showCloneModal: false,
  cloneInitialUrl: "",
  showSshHostsDrawer: false,
  pendingFocusHostId: null,
  pendingHostKeyPrefill: null,
  pendingConfigTab: null,
  pendingFocusKeyId: null,
  pendingFocusProfileId: null,

  setPage: (page) => set({ page }),
  setShowWizard: (showWizard) => set({ showWizard }),
  setShowCloneModal: (showCloneModal, initialUrl) =>
    set({ showCloneModal, cloneInitialUrl: showCloneModal ? (initialUrl ?? "") : "" }),
  openSshHostsDrawer: (opts) =>
    set({
      showSshHostsDrawer: true,
      pendingFocusHostId: opts?.focusHostId ?? null,
      pendingHostKeyPrefill: opts?.createWithKey ?? null,
    }),
  closeSshHostsDrawer: () =>
    set({
      showSshHostsDrawer: false,
      pendingFocusHostId: null,
      pendingHostKeyPrefill: null,
    }),
  consumePendingSshHostAction: () => {
    const focusHostId = get().pendingFocusHostId;
    const createWithKey = get().pendingHostKeyPrefill;
    if (focusHostId !== null || createWithKey !== null) {
      set({ pendingFocusHostId: null, pendingHostKeyPrefill: null });
    }
    return { focusHostId, createWithKey };
  },
  setKeyPurpose: async (keyId, purpose) => {
    try {
      const updated = normalizeConfig(await api.setKeyPurpose(keyId, purpose));
      set((s) => ({
        committedConfig: { ...s.committedConfig, keyPurposes: updated.keyPurposes },
        draftConfig: { ...s.draftConfig, keyPurposes: updated.keyPurposes },
      }));
      await get().refreshKeys();
      return true;
    } catch (err) {
      get().addToast("error", parseBackendError(err).message);
      return false;
    }
  },
  testSshHost: async (hostId) => {
    set((s) => ({
      testingHosts: { ...s.testingHosts, [hostId]: true },
    }));
    try {
      const res = await api.testSshHost(hostId);
      set((s) => ({
        testingHosts: { ...s.testingHosts, [hostId]: false },
        lastTests: { ...s.lastTests, [`ssh_host:${hostId}`]: res },
      }));
      get().addToast(
        res.success ? "success" : "error",
        `${res.targetHost}: ${res.summary} (${res.latencyMs}ms)`,
      );
      return res;
    } catch (err) {
      set((s) => ({
        testingHosts: { ...s.testingHosts, [hostId]: false },
      }));
      get().addToast("error", parseBackendError(err).message);
      return null;
    }
  },
  navigateToConfigTab: (tab) => set({ page: "config", pendingConfigTab: tab }),
  consumePendingConfigTab: () => {
    const val = get().pendingConfigTab;
    if (val !== null) set({ pendingConfigTab: null });
    return val;
  },
  navigateToKey: (keyId) => set({ page: "keys", pendingFocusKeyId: keyId }),
  consumePendingFocusKey: () => {
    const val = get().pendingFocusKeyId;
    if (val !== null) set({ pendingFocusKeyId: null });
    return val;
  },
  navigateToProfile: (profileId) => set({ page: "profiles", pendingFocusProfileId: profileId }),
  consumePendingFocusProfile: () => {
    const val = get().pendingFocusProfileId;
    if (val !== null) set({ pendingFocusProfileId: null });
    return val;
  },
  setRepoFilter: (patch) =>
    set((s) => ({ repoFilter: { ...s.repoFilter, ...patch } })),
  navigateToRepos: (patch) =>
    set({
      page: "repos",
      repoFilter: { ...defaultRepoFilter, ...(patch ?? {}) },
    }),

  scanRepos: async (opts) => {
    const seq = ++scanReposSeq;
    const st = get();
    const roots = opts?.roots ?? st.settings.scanRoots;
    const maxDepth = opts?.maxDepth ?? st.settings.scanMaxDepth;
    if (roots.length === 0) {
      set({
        scanningRepos: false,
        scanError: null,
        scanResult: {
          repos: [],
          scannedRoots: [],
          skippedDirs: 0,
          durationMs: 0,
          mergeSuggestions: [],
          profileRepoCounts: {},
          keyRepoCounts: {},
        },
      });
      return null;
    }
    set({ scanningRepos: true, scanError: null });
    try {
      const res = await api.scanRepos({
        roots,
        maxDepth,
        draftConfig: st.draftConfig,
      });
      if (seq !== scanReposSeq) return null;
      set({ scanResult: res, scanningRepos: false, scanError: null });
      return res;
    } catch (err) {
      if (seq !== scanReposSeq) return null;
      const message = parseBackendError(err).message;
      set({ scanningRepos: false, scanError: message });
      get().addToast("error", message);
      return null;
    }
  },

  addToast: (kind, message) => {
    const id = uid("toast");
    set((s) => ({ toasts: [...s.toasts.slice(-3), { id, kind, message }] }));
    window.setTimeout(() => {
      set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) }));
    }, 4200);
  },

  removeToast: (id) => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })),

  loadBootstrap: async (opts) => {
    const seq = ++bootstrapSeq;
    const startKeysSeq = refreshKeysSeq;
    const startDraftSeq = draftPreviewSeq;
    set({ loading: true, bootstrapError: null });
    try {
      const data = await api.bootstrap();
      if (seq !== bootstrapSeq) return;
      const shouldShowWizard = !data.settings.onboardingCompleted;
      const prev = get();
      const hasPendingDraft = countDraftChanges(prev.committedConfig, prev.draftConfig) > 0;
      const concurrentDraftEdit = prev.bootstrapped && draftPreviewSeq !== startDraftSeq;
      const keepDraft = Boolean(
        prev.bootstrapped && ((opts?.preserveDraft && hasPendingDraft) || concurrentDraftEdit),
      );
      const keepNewerKeys = prev.bootstrapped && refreshKeysSeq !== startKeysSeq;
      const normalizedCfg = normalizeConfig(data.config);
      set({
        loading: false,
        bootstrapped: true,
        bootstrapError: null,
        health: data.health,
        discovery: data.discovery,
        committedConfig: structuredClone(normalizedCfg),
        draftConfig: keepDraft ? prev.draftConfig : structuredClone(normalizedCfg),
        settings: data.settings,
        keys: keepNewerKeys ? prev.keys : data.keys,
        compiledRules: keepDraft ? prev.compiledRules : data.compiledRules,
        externalRules: data.externalRules,
        externalHosts: data.externalHosts,
        issues: keepDraft ? prev.issues : data.issues,
        baseHashes: data.baseHashes,
        lastTests: data.lastTests,
        systemLocale: data.systemLocale,
        showWizard: prev.showWizard || shouldShowWizard,
      });
      if (keepDraft) {
        const previewSeq = ++draftPreviewSeq;
        const draftSnapshot = prev.draftConfig;
        void api
          .previewApply(draftSnapshot)
          .then((preview) => {
            if (previewSeq !== draftPreviewSeq) return;
            set({
              compiledRules: preview.compiledRules,
              issues: preview.issues,
              baseHashes: preview.baseHashes,
            });
          })
          .catch(() => {});
        if (!keepNewerKeys) {
          void get().refreshKeys();
        }
      }
      if (data.corruptStoreBackup) {
        const zh = resolveLocale(data.settings.language, data.systemLocale) === "zh";
        get().addToast(
          "warning",
          zh
            ? `检测到损坏的 state.json，已备份至 ${data.corruptStoreBackup}`
            : `Detected a corrupt state.json and backed it up to ${data.corruptStoreBackup}`,
        );
      }
      // Silently refresh repo scan counts in background if scanRoots are already configured
      if (data.settings.scanRoots.length > 0 && !get().scanningRepos && !keepDraft) {
        void get().scanRepos({
          roots: data.settings.scanRoots,
          maxDepth: data.settings.scanMaxDepth,
        });
      }
    } catch (err) {
      if (seq !== bootstrapSeq) return;
      const e = parseBackendError(err);
      set({ loading: false, bootstrapError: e.message });
      get().addToast("error", e.message);
    }
  },

  loadInstalledTerminals: async (force = false) => {
    if (get().terminalsLoaded && !force) return;
    try {
      const list = await api.listInstalledTerminals();
      set({ installedTerminals: list, terminalsLoaded: true });
    } catch {
      set({ terminalsLoaded: true });
    }
  },

  refreshKeys: async () => {
    const seq = ++refreshKeysSeq;
    try {
      const keys = await api.listKeys(get().draftConfig);
      if (seq !== refreshKeysSeq) return;
      set({ keys });
    } catch (err) {
      if (seq !== refreshKeysSeq) return;
      get().addToast("error", parseBackendError(err).message);
    }
  },

  setDraftConfig: async (next) => {
    const seq = ++draftPreviewSeq;
    set({ draftConfig: structuredClone(next) });
    try {
      const preview = await api.previewApply(next);
      if (seq !== draftPreviewSeq) return;
      set({
        compiledRules: preview.compiledRules,
        issues: preview.issues,
      });
    } catch {
      // ignore transient preview failures
    }
  },

  discardDraft: async () => {
    const seq = ++draftPreviewSeq;
    const committed = structuredClone(get().committedConfig);
    set({ draftConfig: committed });
    try {
      const preview = await api.previewApply(committed);
      if (seq !== draftPreviewSeq) return;
      set({
        compiledRules: preview.compiledRules,
        issues: preview.issues,
        baseHashes: preview.baseHashes,
      });
    } catch {
      // ignore
    }
  },

  openDiffPreview: async (opts) => {
    const seq = ++diffPreviewSeq;
    const state = get();
    const zh = resolveLocale(state.settings.language, state.systemLocale) === "zh";
    const cfg = opts?.config ?? state.draftConfig;
    const reason = opts?.reason ?? (zh ? "应用配置变更" : "Apply config changes");
    try {
      const preview = await api.previewApply(cfg, opts?.strip ?? null);
      if (seq !== diffPreviewSeq) return;
      // Do NOT overwrite global compiledRules / issues before user confirms,
      // otherwise cancelling DiffConfirmModal leaves uncommitted preview state behind.
      set({
        pendingDiff: {
          draftConfig: structuredClone(cfg),
          reason,
          forced: Boolean(opts?.forced),
          strip: opts?.strip ?? null,
          completeOnboarding: opts?.completeOnboarding,
          preview,
          externalConflictPath: null,
          onApplied: opts?.onApplied,
        },
      });
    } catch (err) {
      if (seq !== diffPreviewSeq) return;
      get().addToast("error", parseBackendError(err).message);
    }
  },

  closeDiffPreview: () => {
    diffPreviewSeq++;
    set({ pendingDiff: null });
  },

  commitOrStage: async ({ nextConfig, reason, forceDiff, strip, completeOnboarding }) => {
    const state = get();
    if (state.applying) return false;
    const locale = resolveLocale(state.settings.language, state.systemLocale);
    const zh = locale === "zh";

    // Block routine mutations in read-only mode (unless actively leaving read-only mode!)
    if (
      state.committedConfig.protectionMode === "read_only" &&
      nextConfig.protectionMode === "read_only"
    ) {
      get().addToast(
        "warning",
        zh
          ? "当前处于只读观察模式，无法修改配置文件"
          : "Read-only observation mode is active; writes are disabled",
      );
      return false;
    }

    // High-risk actions ALWAYS require mandatory Diff preview confirmation
    if (forceDiff) {
      await get().openDiffPreview({
        config: nextConfig,
        reason,
        forced: true,
        strip,
        completeOnboarding,
      });
      return true;
    }

    // Full draft mode: stage locally and update Pending pill
    if (state.settings.writeMode === "draft") {
      await get().setDraftConfig(nextConfig);
      get().addToast(
        "info",
        zh ? "已暂存到草稿，点击顶部「待应用」预览并写入" : "Staged in draft — click Pending to preview & apply",
      );
      return true;
    }

    // Compromise mode (default): routine saves snapshot & apply immediately
    set({ applying: true });
    try {
      const preview = await api.previewApply(nextConfig, strip ?? null);
      if (preview.hasErrors) {
        diffPreviewSeq++;
        set({
          applying: false,
          pendingDiff: {
            draftConfig: structuredClone(nextConfig),
            reason,
            forced: true,
            strip: strip ?? null,
            completeOnboarding,
            preview,
          },
        });
        return false;
      }

      const res = await api.applyChanges({
        draftConfig: nextConfig,
        expectedHashes: preview.baseHashes,
        reason,
        strip: strip ?? null,
        completeOnboarding,
      });

      await get().loadBootstrap();
      set({ applying: false });
      get().addToast(
        "success",
        res.snapshotId
          ? zh
            ? `已保存并原子写入（已自动备份快照）`
            : `Saved & applied atomically (snapshot created)`
          : zh
            ? "已保存（配置文件无变化）"
            : "Saved (no file changes needed)",
      );
      return true;
    } catch (err) {
      const parsed = parseBackendError(err);
      set({ applying: false });
      if (parsed.code === "EXTERNAL_MODIFICATION") {
        const seq = ++diffPreviewSeq;
        const preview = await api.previewApply(nextConfig, strip ?? null).catch(() => null);
        if (preview) {
          if (seq === diffPreviewSeq) {
            set({
              pendingDiff: {
                draftConfig: structuredClone(nextConfig),
                reason,
                forced: true,
                strip: strip ?? null,
                completeOnboarding,
                preview,
                externalConflictPath: parsed.message,
              },
            });
          }
        } else {
          get().addToast("error", parsed.message);
        }
      } else {
        get().addToast("error", parsed.message);
      }
      return false;
    }
  },

  confirmPendingApply: async () => {
    if (get().applying) return false;
    const pending = get().pendingDiff;
    if (!pending) return false;
    const locale = resolveLocale(get().settings.language, get().systemLocale);
    const zh = locale === "zh";

    set({ applying: true });
    try {
      const res = await api.applyChanges({
        draftConfig: pending.draftConfig,
        expectedHashes: pending.preview.baseHashes,
        reason: pending.reason,
        strip: pending.strip ?? null,
        completeOnboarding: pending.completeOnboarding,
      });
      diffPreviewSeq++;
      set({ pendingDiff: null });
      await get().loadBootstrap();
      set({ applying: false });
      if (pending.completeOnboarding) {
        set({ showWizard: false });
      }
      pending.onApplied?.();
      get().addToast(
        "success",
        res.snapshotId
          ? zh
            ? `变更已应用（${res.appliedFiles.length} 个文件，已自动快照备份）`
            : `Applied ${res.appliedFiles.length} file(s) with automatic snapshot`
          : zh
            ? "配置状态已更新"
            : "Configuration updated",
      );
      return true;
    } catch (err) {
      const parsed = parseBackendError(err);
      set({ applying: false });
      if (parsed.code === "EXTERNAL_MODIFICATION") {
        set((s) =>
          s.pendingDiff
            ? { pendingDiff: { ...s.pendingDiff, externalConflictPath: parsed.message } }
            : {},
        );
      } else {
        get().addToast("error", parsed.message);
      }
      return false;
    }
  },

  enterReadOnly: async (completeOnboarding) => {
    try {
      await api.enterReadOnlyMode(completeOnboarding);
      await get().loadBootstrap();
      if (completeOnboarding) set({ showWizard: false });
      const zh = resolveLocale(get().settings.language, get().systemLocale) === "zh";
      get().addToast(
        "info",
        zh ? "已进入只读观察模式，未修改任何配置文件" : "Entered Read-Only Observe mode (no files changed)",
      );
    } catch (err) {
      get().addToast("error", parseBackendError(err).message);
    }
  },

  saveSettings: (patch, opts) => {
    const run = async (): Promise<boolean> => {
      const next: AppSettings = {
        ...get().settings,
        ...patch,
      };
      try {
        const saved = await api.updateSettings(next);
        set({ settings: saved });
        if (!opts?.silentToast) {
          const zh = resolveLocale(saved.language, get().systemLocale) === "zh";
          get().addToast("success", zh ? "设置已保存" : "Settings saved");
        }
        return true;
      } catch (err) {
        get().addToast("error", parseBackendError(err).message);
        return false;
      }
    };
    const resultPromise = settingsSaveQueue.then(run, run);
    settingsSaveQueue = resultPromise.then(
      () => undefined,
      () => undefined,
    );
    return resultPromise;
  },

  testEndpoint: async (profileId, endpointId, targetHost) => {
    set((s) => ({
      testingEndpoints: { ...s.testingEndpoints, [endpointId]: true },
    }));
    try {
      const res = await api.testEndpointSsh(profileId, endpointId, targetHost);
      set((s) => ({
        testingEndpoints: { ...s.testingEndpoints, [endpointId]: false },
        lastTests: { ...s.lastTests, [endpointId]: res },
      }));
      get().addToast(
        res.success ? "success" : "error",
        `${targetHost}: ${res.summary} (${res.latencyMs}ms)`,
      );
      return res;
    } catch (err) {
      set((s) => ({
        testingEndpoints: { ...s.testingEndpoints, [endpointId]: false },
      }));
      get().addToast("error", parseBackendError(err).message);
      return null;
    }
  },

  testAllEndpoints: async () => {
    const zh = resolveLocale(get().settings.language, get().systemLocale) === "zh";
    set({ testingAll: true });
    try {
      const results = await api.testAllEndpointsSsh();
      const map = { ...get().lastTests };
      for (const r of results) {
        map[r.endpointId] = r;
      }
      set({ testingAll: false, lastTests: map });
      const ok = results.filter((r) => r.success).length;
      if (results.length === 0) {
        get().addToast("info", zh ? "没有已启用的连接可供测试" : "No enabled endpoints to test");
      } else {
        get().addToast(
          ok === results.length ? "success" : "warning",
          zh
            ? `连接测试完成：${ok}/${results.length} 个端点连通`
            : `SSH test complete: ${ok}/${results.length} endpoints connected`,
        );
      }
    } catch (err) {
      set({ testingAll: false });
      get().addToast("error", parseBackendError(err).message);
    }
  },
}));

export function useI18n(): { locale: Locale; zh: boolean; t: Dict } {
  const language = useAppStore((s) => s.settings.language);
  const systemLocale = useAppStore((s) => s.systemLocale);
  const locale = resolveLocale(language, systemLocale);
  return { locale, zh: locale === "zh", t: dictionaries[locale] };
}
