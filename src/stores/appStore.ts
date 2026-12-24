import { create } from "zustand";
import { dictionaries, resolveLocale, type Dict, type Locale } from "@/lib/i18n";
import { api } from "@/lib/ipc";
import { matchSshKeyMeta, parseBackendError, uid } from "@/lib/utils";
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
  durationMs?: number;
}

export interface TestTerminalEntry {
  key: string;
  profileId: string;
  endpointId: string;
  profileName: string;
  profileColor: string;
  targetHost: string;
  keyPath: string;
  keyAlgorithm: string | null;
  command: string;
  status: "running" | "success" | "error";
  verbose: boolean;
  result: SshTestResult | null;
  startedAt: string;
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
  testLogs: TestTerminalEntry[];
  terminalOpen: boolean;
  terminalCollapsed: boolean;
  terminalExpandedHeight: boolean;
  terminalHeight: number;
  activeTerminalTab: "all" | string;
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
  syncKeyPurposeLocal: (keyId: string, purpose: KeyPurpose | null) => void;
  testSshHost: (hostId: string, opts?: { verbose?: boolean; silentToast?: boolean }) => Promise<SshTestResult | null>;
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

  loadBootstrap: (opts?: { preserveDraft?: boolean; clearLastTests?: boolean }) => Promise<void>;
  loadInstalledTerminals: (force?: boolean) => Promise<void>;
  refreshKeys: () => Promise<void>;
  setKeysFromCommand: (keys: SshKeyMeta[]) => void;

  /** Mutate draft config directly (used in full draft mode or previewing) */
  setDraftConfig: (next: ManagedConfig) => Promise<void>;
  discardDraft: () => Promise<void>;
  clearPersistedDraftStorage: () => void;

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
  }) => Promise<boolean>;
  closeDiffPreview: () => void;
  confirmPendingApply: () => Promise<boolean>;

  enterReadOnly: (completeOnboarding: boolean) => Promise<void>;
  saveSettings: (patch: Partial<AppSettings>, opts?: { silentToast?: boolean }) => Promise<boolean>;

  testEndpoint: (
    profileId: string,
    endpointId: string,
    targetHost: string,
    opts?: { verbose?: boolean; openTerminal?: boolean; focusTab?: boolean; replaceLogs?: boolean },
  ) => Promise<SshTestResult | null>;
  testAllEndpoints: () => Promise<void>;
  inspectEndpointTest: (profileId: string, endpointId: string, targetHost: string) => void;
  setActiveTerminalTab: (tab: "all" | string) => void;
  setTerminalCollapsed: (collapsed: boolean) => void;
  setTerminalHeight: (height: number) => void;
  toggleTerminalExpandedHeight: () => void;
  hideTestTerminal: () => void;
  reopenTestTerminal: () => void;
  closeTestTerminal: () => void;
  clearTestLogs: () => void;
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

export function normalizeConfig(cfg: ManagedConfig): ManagedConfig {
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
let settingsSeq = 0;
let settingsSaveQueue: Promise<void> = Promise.resolve();
const endpointTestSeq = new Map<string, number>();
const hostTestSeq = new Map<string, number>();

export const STAGED_DRAFT_STORAGE_KEY = "sshift.stagedDraft.v1";
const TERMINAL_HEIGHT_STORAGE_KEY = "sshift.terminalHeight.v1";

export type KeyValueStorage = Pick<Storage, "getItem" | "setItem" | "removeItem">;

function defaultLocalStorage(): KeyValueStorage | null {
  return typeof window !== "undefined" ? window.localStorage : null;
}

function loadSavedTerminalHeight(): number {
  if (typeof window === "undefined") return 156;
  try {
    const raw = window.localStorage.getItem(TERMINAL_HEIGHT_STORAGE_KEY);
    const n = raw ? Number(raw) : NaN;
    if (Number.isFinite(n) && n >= 96 && n <= 480) return Math.round(n);
  } catch {
    // ignore
  }
  return 156;
}

function saveTerminalHeight(h: number): void {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem(TERMINAL_HEIGHT_STORAGE_KEY, String(Math.round(h)));
  } catch {
    // ignore
  }
}

function canonicalKeyPurposes(map: Record<string, KeyPurpose> | undefined): string {
  const entries = Object.entries(map ?? {})
    .map(([k, v]) => [k.trim().toLowerCase(), v] as const)
    .filter(([k]) => Boolean(k))
    .sort(([a], [b]) => a.localeCompare(b));
  return JSON.stringify(entries);
}

export function applyKeyPurposeUpdate(
  map: Record<string, KeyPurpose> | undefined,
  keyId: string,
  purpose: KeyPurpose | null,
): Record<string, KeyPurpose> {
  const targetLower = keyId.trim().toLowerCase();
  const next: Record<string, KeyPurpose> = {};
  for (const [k, v] of Object.entries(map ?? {})) {
    if (k.trim().toLowerCase() !== targetLower) {
      next[k] = v;
    }
  }
  if (purpose && keyId.trim()) {
    next[keyId.trim()] = purpose;
  }
  return next;
}

export function configFingerprint(cfg: ManagedConfig): string {
  const norm = normalizeConfig(cfg);
  return JSON.stringify({
    ...norm,
    keyPurposes: canonicalKeyPurposes(norm.keyPurposes),
  });
}

export function savePersistedDraft(
  committed: ManagedConfig,
  draft: ManagedConfig,
  storage: KeyValueStorage | null = defaultLocalStorage(),
): void {
  if (!storage) return;
  try {
    if (countDraftChanges(committed, draft) === 0) {
      storage.removeItem(STAGED_DRAFT_STORAGE_KEY);
      return;
    }
    storage.setItem(
      STAGED_DRAFT_STORAGE_KEY,
      JSON.stringify({
        baseFingerprint: configFingerprint(committed),
        draftConfig: normalizeConfig(draft),
      }),
    );
  } catch {
    // Ignore storage quota or restricted webview errors
  }
}

export function clearPersistedDraft(
  storage: KeyValueStorage | null = defaultLocalStorage(),
): void {
  if (!storage) return;
  try {
    storage.removeItem(STAGED_DRAFT_STORAGE_KEY);
  } catch {
    // ignore
  }
}

export function loadPersistedDraft(
  committed: ManagedConfig,
  storage: KeyValueStorage | null = defaultLocalStorage(),
): ManagedConfig | null {
  if (!storage) return null;
  try {
    const raw = storage.getItem(STAGED_DRAFT_STORAGE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as {
      baseFingerprint?: unknown;
      draftConfig?: unknown;
    };
    if (
      typeof parsed?.baseFingerprint !== "string" ||
      parsed.baseFingerprint !== configFingerprint(committed) ||
      typeof parsed.draftConfig !== "object" ||
      parsed.draftConfig === null ||
      !Array.isArray((parsed.draftConfig as ManagedConfig).profiles)
    ) {
      storage.removeItem(STAGED_DRAFT_STORAGE_KEY);
      return null;
    }
    const restored = normalizeConfig(parsed.draftConfig as ManagedConfig);
    if (countDraftChanges(committed, restored) === 0) {
      storage.removeItem(STAGED_DRAFT_STORAGE_KEY);
      return null;
    }
    return restored;
  } catch {
    clearPersistedDraft(storage);
    return null;
  }
}

export function collectValidTestKeys(committed: ManagedConfig, draft: ManagedConfig): Set<string> {
  const valid = new Set<string>();
  for (const cfg of [committed, draft]) {
    for (const p of cfg.profiles) {
      for (const ep of p.endpoints) {
        valid.add(ep.id);
      }
    }
    for (const h of cfg.sshHosts ?? []) {
      valid.add(`ssh_host:${h.id}`);
    }
  }
  return valid;
}

function nextEndpointTestSeq(endpointId: string): number {
  const next = (endpointTestSeq.get(endpointId) ?? 0) + 1;
  endpointTestSeq.set(endpointId, next);
  return next;
}

export function mergeLastTests(
  incoming: Record<string, SshTestResult>,
  existing: Record<string, SshTestResult>,
  bootstrapStartedAt: number,
  validIds: Set<string>,
): Record<string, SshTestResult> {
  const merged: Record<string, SshTestResult> = { ...incoming };
  for (const [key, prevItem] of Object.entries(existing)) {
    if (!validIds.has(key)) continue;
    const prevTime = Date.parse(prevItem.testedAt);
    if (!Number.isFinite(prevTime) || prevTime < bootstrapStartedAt) {
      continue;
    }
    const incItem = merged[key];
    if (!incItem) {
      merged[key] = prevItem;
      continue;
    }
    const incTime = Date.parse(incItem.testedAt);
    if (!Number.isFinite(incTime) || prevTime > incTime) {
      merged[key] = prevItem;
    }
  }
  return merged;
}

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
  if (canonicalKeyPurposes(committed.keyPurposes) !== canonicalKeyPurposes(draft.keyPurposes)) {
    count++;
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
  testLogs: [],
  terminalOpen: false,
  terminalCollapsed: false,
  terminalExpandedHeight: false,
  terminalHeight: loadSavedTerminalHeight(),
  activeTerminalTab: "all",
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
      set((s) => {
        const nextCommitted = { ...s.committedConfig, keyPurposes: updated.keyPurposes };
        const nextDraft = { ...s.draftConfig, keyPurposes: updated.keyPurposes };
        if (countDraftChanges(nextCommitted, nextDraft) > 0) {
          draftPreviewSeq++;
          savePersistedDraft(nextCommitted, nextDraft);
        }
        return {
          committedConfig: nextCommitted,
          draftConfig: nextDraft,
        };
      });
      await get().refreshKeys();
      return true;
    } catch (err) {
      get().addToast("error", parseBackendError(err).message);
      return false;
    }
  },
  syncKeyPurposeLocal: (keyId, purpose) => {
    set((s) => {
      const nextCommitted = {
        ...s.committedConfig,
        keyPurposes: applyKeyPurposeUpdate(s.committedConfig.keyPurposes, keyId, purpose),
      };
      const nextDraft = {
        ...s.draftConfig,
        keyPurposes: applyKeyPurposeUpdate(s.draftConfig.keyPurposes, keyId, purpose),
      };
      if (countDraftChanges(nextCommitted, nextDraft) > 0) {
        draftPreviewSeq++;
        savePersistedDraft(nextCommitted, nextDraft);
      }
      return {
        committedConfig: nextCommitted,
        draftConfig: nextDraft,
      };
    });
  },
  testSshHost: async (hostId, opts) => {
    const verbose = Boolean(opts?.verbose);
    const seq = (hostTestSeq.get(hostId) ?? 0) + 1;
    hostTestSeq.set(hostId, seq);
    set((s) => ({
      testingHosts: { ...s.testingHosts, [hostId]: true },
    }));
    try {
      const res = await api.testSshHost(hostId, verbose);
      if (hostTestSeq.get(hostId) !== seq) return null;
      set((s) => ({
        testingHosts: { ...s.testingHosts, [hostId]: false },
        lastTests: { ...s.lastTests, [`ssh_host:${hostId}`]: res },
      }));
      if (!opts?.silentToast) {
        get().addToast(
          res.success ? "success" : "error",
          `${res.targetHost}: ${res.summary} (${res.latencyMs}ms)`,
        );
      }
      return res;
    } catch (err) {
      if (hostTestSeq.get(hostId) !== seq) return null;
      const msg = parseBackendError(err).message;
      const st = get();
      const host =
        st.committedConfig.sshHosts?.find((h) => h.id === hostId) ??
        st.draftConfig.sshHosts?.find((h) => h.id === hostId);
      const alias = host?.alias || hostId;
      const errResult: SshTestResult = {
        endpointId: hostId,
        profileId: "ssh_host",
        targetHost: alias,
        success: false,
        authenticatedUser: null,
        exitCode: null,
        latencyMs: 0,
        summary: msg,
        rawOutput: msg,
        testedAt: new Date().toISOString(),
        command: `ssh ${verbose ? "-Tv" : "-T"} ${alias} true`,
        verbose,
      };
      set((s) => ({
        testingHosts: { ...s.testingHosts, [hostId]: false },
        lastTests: { ...s.lastTests, [`ssh_host:${hostId}`]: errResult },
      }));
      get().addToast("error", msg);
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
    const durationMs = kind === "error" || kind === "warning" ? 8000 : 4200;
    set((s) => ({ toasts: [...s.toasts.slice(-3), { id, kind, message, durationMs }] }));
  },

  removeToast: (id) => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })),

  loadBootstrap: async (opts) => {
    const seq = ++bootstrapSeq;
    const bootstrapStartedAt = Date.now();
    const startKeysSeq = refreshKeysSeq;
    const startDraftSeq = draftPreviewSeq;
    const startSettingsSeq = settingsSeq;
    if (opts?.clearLastTests) {
      clearPersistedDraft();
    }
    set({ loading: true, bootstrapError: null });
    try {
      const data = await api.bootstrap();
      if (seq !== bootstrapSeq) return;
      const prev = get();
      const keepNewerSettings = prev.bootstrapped && settingsSeq !== startSettingsSeq;
      const effectiveSettings = keepNewerSettings ? prev.settings : data.settings;
      const shouldShowWizard = !effectiveSettings.onboardingCompleted;
      const hasPendingDraft = countDraftChanges(prev.committedConfig, prev.draftConfig) > 0;
      const concurrentDraftEdit = prev.bootstrapped && draftPreviewSeq !== startDraftSeq;
      const keepDraft = Boolean(
        !opts?.clearLastTests &&
          prev.bootstrapped &&
          ((opts?.preserveDraft && hasPendingDraft) || concurrentDraftEdit),
      );
      const keepNewerKeys = prev.bootstrapped && refreshKeysSeq !== startKeysSeq;
      const normalizedCfg = normalizeConfig(data.config);
      let restoredDraft: ManagedConfig | null = null;
      if (!prev.bootstrapped && !opts?.clearLastTests) {
        restoredDraft = loadPersistedDraft(normalizedCfg);
      }
      const nextDraft = keepDraft
        ? prev.draftConfig
        : restoredDraft
          ? restoredDraft
          : structuredClone(normalizedCfg);
      const hasEffectiveDraft = keepDraft || Boolean(restoredDraft);
      if (hasEffectiveDraft) {
        savePersistedDraft(normalizedCfg, nextDraft);
      } else {
        clearPersistedDraft();
      }
      const validTestIds = collectValidTestKeys(normalizedCfg, nextDraft);
      const nextLastTests = opts?.clearLastTests
        ? data.lastTests
        : mergeLastTests(data.lastTests, prev.lastTests, bootstrapStartedAt, validTestIds);
      const nextTestLogs = opts?.clearLastTests
        ? prev.testLogs.filter((entry) => validTestIds.has(entry.endpointId))
        : prev.testLogs;
      set({
        loading: false,
        bootstrapped: true,
        bootstrapError: null,
        health: data.health,
        discovery: data.discovery,
        committedConfig: structuredClone(normalizedCfg),
        draftConfig: nextDraft,
        settings: effectiveSettings,
        keys: keepNewerKeys || keepDraft ? prev.keys : data.keys,
        compiledRules: keepDraft ? prev.compiledRules : data.compiledRules,
        externalRules: data.externalRules,
        externalHosts: data.externalHosts,
        issues: keepDraft ? prev.issues : data.issues,
        baseHashes: data.baseHashes,
        lastTests: nextLastTests,
        testLogs: nextTestLogs,
        systemLocale: data.systemLocale,
        showWizard: prev.showWizard || shouldShowWizard,
      });
      if (hasEffectiveDraft) {
        const previewSeq = ++draftPreviewSeq;
        const draftSnapshot = nextDraft;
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
        if (restoredDraft) {
          const zh = resolveLocale(effectiveSettings.language, data.systemLocale) === "zh";
          get().addToast(
            "info",
            zh
              ? "已恢复上次未应用的草稿变更，可点击顶部「待应用」查看并写入"
              : "Restored your uncommitted draft changes — click Pending to review & apply",
          );
        }
      }
      if (data.corruptStoreBackup) {
        const zh = resolveLocale(effectiveSettings.language, data.systemLocale) === "zh";
        get().addToast(
          "warning",
          zh
            ? `检测到损坏的 state.json，已备份至 ${data.corruptStoreBackup}`
            : `Detected a corrupt state.json and backed it up to ${data.corruptStoreBackup}`,
        );
      }
      // Silently refresh repo scan counts in background if scanRoots are already configured
      if (effectiveSettings.scanRoots.length > 0 && !get().scanningRepos && !hasEffectiveDraft) {
        void get().scanRepos({
          roots: effectiveSettings.scanRoots,
          maxDepth: effectiveSettings.scanMaxDepth,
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

  setKeysFromCommand: (keys) => {
    refreshKeysSeq++;
    set({ keys });
  },

  setDraftConfig: async (next) => {
    const seq = ++draftPreviewSeq;
    const cloned = structuredClone(next);
    set({ draftConfig: cloned });
    savePersistedDraft(get().committedConfig, cloned);
    try {
      const preview = await api.previewApply(cloned);
      if (seq !== draftPreviewSeq) return;
      set({
        compiledRules: preview.compiledRules,
        issues: preview.issues,
      });
    } catch {
      // ignore transient preview failures
    } finally {
      if (seq === draftPreviewSeq) {
        void get().refreshKeys();
      }
    }
  },

  discardDraft: async () => {
    const seq = ++draftPreviewSeq;
    const committed = structuredClone(get().committedConfig);
    clearPersistedDraft();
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
    } finally {
      if (seq === draftPreviewSeq) {
        void get().refreshKeys();
      }
    }
  },

  clearPersistedDraftStorage: () => {
    clearPersistedDraft();
  },

  openDiffPreview: async (opts) => {
    const seq = ++diffPreviewSeq;
    const state = get();
    const zh = resolveLocale(state.settings.language, state.systemLocale) === "zh";
    const cfg = opts?.config ?? state.draftConfig;
    const reason = opts?.reason ?? (zh ? "应用配置变更" : "Apply config changes");
    try {
      const preview = await api.previewApply(cfg, opts?.strip ?? null);
      if (seq !== diffPreviewSeq) return false;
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
      return true;
    } catch (err) {
      if (seq !== diffPreviewSeq) return false;
      get().addToast("error", parseBackendError(err).message);
      return false;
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
      return await get().openDiffPreview({
        config: nextConfig,
        reason,
        forced: true,
        strip,
        completeOnboarding,
      });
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

    // Compromise mode guard: if unreviewed staged drafts exist (e.g. from prior Draft Mode),
    // open Diff confirmation instead of silently flushing them alongside this edit.
    if (countDraftChanges(state.committedConfig, state.draftConfig) > 0) {
      return await get().openDiffPreview({
        config: nextConfig,
        reason,
        forced: true,
        strip,
        completeOnboarding,
      });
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

      clearPersistedDraft();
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
      clearPersistedDraft();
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
      clearPersistedDraft();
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
    settingsSeq++;
    const run = async (): Promise<boolean> => {
      settingsSeq++;
      const next: AppSettings = {
        ...get().settings,
        ...patch,
      };
      try {
        const saved = await api.updateSettings(next);
        settingsSeq++;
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

  testEndpoint: async (profileId, endpointId, targetHost, opts) => {
    const verbose = Boolean(opts?.verbose);
    const openTerminal = opts?.openTerminal ?? true;
    const focusTab = opts?.focusTab ?? true;
    const replaceLogs = opts?.replaceLogs ?? true;
    const seq = nextEndpointTestSeq(endpointId);

    const st = get();
    const profile =
      st.committedConfig.profiles.find((p) => p.id === profileId) ??
      st.draftConfig.profiles.find((p) => p.id === profileId);
    const ep = profile?.endpoints.find((e) => e.id === endpointId);
    const keyMeta = ep
      ? matchSshKeyMeta(st.keys, ep.keyId, ep.keyPath, {
          os: st.health?.os,
          homeDir: st.health?.homeDir,
        })
      : undefined;
    const keyPath = keyMeta?.displayPath || ep?.keyPath || ep?.keyId || "";
    const keyAlgorithm = keyMeta ? keyMeta.algorithm.toUpperCase() : null;
    const isDirect =
      profile?.routeStrategy === "ssh_command" &&
      !ep?.isDefaultHost &&
      !(ep?.aliases ?? []).some((a) => a.trim());
    const initialCommand = isDirect && ep
      ? `ssh ${verbose ? "-Tv" : "-T"} -i ${keyPath || ep.keyPath}${ep.port && ep.port !== 22 ? ` -p ${ep.port}` : ""} ${ep.user || "git"}@${ep.hostname}`
      : `ssh ${verbose ? "-Tv" : "-T"} ${targetHost}`;

    const runningEntry: TestTerminalEntry = {
      key: endpointId,
      profileId,
      endpointId,
      profileName: profile?.name ?? profileId,
      profileColor: profile?.color ?? "#3b82f6",
      targetHost,
      keyPath,
      keyAlgorithm,
      command: initialCommand,
      status: "running",
      verbose,
      result: null,
      startedAt: new Date().toISOString(),
    };

    set((s) => {
      const idx = s.testLogs.findIndex((e) => e.key === endpointId);
      const nextLogs = replaceLogs
        ? [runningEntry]
        : idx >= 0
          ? s.testLogs.map((e, i) => (i === idx ? runningEntry : e))
          : [...s.testLogs.slice(-24), runningEntry];
      return {
        testingEndpoints: { ...s.testingEndpoints, [endpointId]: true },
        testLogs: nextLogs,
        ...(openTerminal
          ? {
              terminalOpen: true,
              terminalCollapsed: false,
              ...(focusTab ? { activeTerminalTab: endpointId } : {}),
            }
          : {}),
      };
    });

    try {
      const res = await api.testEndpointSsh(profileId, endpointId, targetHost, verbose);
      if (endpointTestSeq.get(endpointId) !== seq) return null;
      set((s) => ({
        testingEndpoints: { ...s.testingEndpoints, [endpointId]: false },
        lastTests: { ...s.lastTests, [endpointId]: res },
        testLogs: s.testLogs.map((e) =>
          e.key === endpointId
            ? {
                ...e,
                targetHost: res.targetHost || e.targetHost,
                command: res.command || e.command,
                verbose: res.verbose ?? verbose,
                status: res.success ? "success" : "error",
                result: res,
              }
            : e,
        ),
      }));
      return res;
    } catch (err) {
      if (endpointTestSeq.get(endpointId) !== seq) return null;
      const msg = parseBackendError(err).message;
      const errResult: SshTestResult = {
        endpointId,
        profileId,
        targetHost,
        success: false,
        authenticatedUser: null,
        exitCode: null,
        latencyMs: 0,
        summary: msg,
        rawOutput: msg,
        testedAt: new Date().toISOString(),
        command: initialCommand,
        verbose,
      };
      set((s) => ({
        testingEndpoints: { ...s.testingEndpoints, [endpointId]: false },
        lastTests: { ...s.lastTests, [endpointId]: errResult },
        testLogs: s.testLogs.map((e) =>
          e.key === endpointId ? { ...e, status: "error", result: errResult } : e,
        ),
      }));
      return null;
    }
  },

  testAllEndpoints: async () => {
    if (get().testingAll) return;
    const st = get();
    const zh = resolveLocale(st.settings.language, st.systemLocale) === "zh";
    const batchEntries: TestTerminalEntry[] = [];
    const nowIso = new Date().toISOString();

    for (const p of st.committedConfig.profiles.filter((p) => p.enabled)) {
      for (const ep of p.endpoints) {
        const firstAlias = ep.aliases.map((a) => a.trim()).find((a) => Boolean(a));
        const isDirect =
          p.routeStrategy === "ssh_command" && !ep.isDefaultHost && !firstAlias;
        const targetHost = isDirect
          ? ep.hostname.trim()
          : ep.isDefaultHost
            ? ep.hostname.trim()
            : firstAlias || ep.hostname.trim();
        if (!targetHost) continue;
        const keyMeta = matchSshKeyMeta(st.keys, ep.keyId, ep.keyPath, {
          os: st.health?.os,
          homeDir: st.health?.homeDir,
        });
        const keyPath = keyMeta?.displayPath || ep.keyPath || ep.keyId || "";
        const keyAlgorithm = keyMeta ? keyMeta.algorithm.toUpperCase() : null;
        const cmd = isDirect
          ? `ssh -T -i ${keyPath || ep.keyPath}${ep.port && ep.port !== 22 ? ` -p ${ep.port}` : ""} ${ep.user || "git"}@${ep.hostname.trim()}`
          : `ssh -T ${targetHost}`;
        batchEntries.push({
          key: ep.id,
          profileId: p.id,
          endpointId: ep.id,
          profileName: p.name,
          profileColor: p.color,
          targetHost: isDirect && ep.port && ep.port !== 22 ? `${ep.hostname.trim()}:${ep.port}` : targetHost,
          keyPath,
          keyAlgorithm,
          command: cmd,
          status: "running",
          verbose: false,
          result: null,
          startedAt: nowIso,
        });
      }
    }

    if (batchEntries.length === 0) {
      get().addToast("info", zh ? "没有已启用的连接可供测试" : "No enabled endpoints to test");
      return;
    }

    const batchSeq = new Map<string, number>();
    for (const entry of batchEntries) {
      batchSeq.set(entry.endpointId, nextEndpointTestSeq(entry.endpointId));
    }
    const isStaleForBatch = (endpointId: string) => {
      const expected = batchSeq.get(endpointId);
      const current = endpointTestSeq.get(endpointId) ?? 0;
      return expected !== undefined ? current !== expected : current > 0;
    };

    set((s) => {
      const nextTestingEndpoints = { ...s.testingEndpoints };
      for (const entry of batchEntries) {
        nextTestingEndpoints[entry.endpointId] = false;
      }
      return {
        testingAll: true,
        testingEndpoints: nextTestingEndpoints,
        testLogs: batchEntries,
        terminalOpen: true,
        terminalCollapsed: false,
        activeTerminalTab: batchEntries.length > 1 ? "all" : batchEntries[0].key,
      };
    });

    const applyResult = (r: SshTestResult) => {
      if (isStaleForBatch(r.endpointId)) return;
      set((s) => ({
        lastTests: { ...s.lastTests, [r.endpointId]: r },
        testLogs: s.testLogs.map((e) =>
          e.key === r.endpointId
            ? {
                ...e,
                targetHost: r.targetHost || e.targetHost,
                command: r.command || e.command,
                verbose: r.verbose ?? false,
                status: r.success ? "success" : "error",
                result: r,
              }
            : e,
        ),
      }));
    };

    let unlisten: (() => void) | null = null;
    try {
      unlisten = await api.onSshTestProgress(applyResult);
      const results = await api.testAllEndpointsSsh();
      const byId = new Map<string, SshTestResult>();
      for (const r of results) {
        if (isStaleForBatch(r.endpointId)) continue;
        byId.set(r.endpointId, r);
      }
      const noResultMsg = zh ? "未返回测试结果" : "No test result returned";
      const nowDoneIso = new Date().toISOString();
      set((s) => {
        const nextLastTests = { ...s.lastTests };
        for (const [id, r] of byId) {
          nextLastTests[id] = r;
        }
        return {
          testingAll: false,
          lastTests: nextLastTests,
          testLogs: s.testLogs.map((e) => {
            if (isStaleForBatch(e.endpointId)) return e;
            const r = byId.get(e.key);
            if (r) {
              return {
                ...e,
                targetHost: r.targetHost || e.targetHost,
                command: r.command || e.command,
                verbose: r.verbose ?? false,
                status: r.success ? "success" : "error",
                result: r,
              };
            }
            if (e.status === "running" && batchSeq.has(e.endpointId)) {
              return {
                ...e,
                status: "error",
                result: {
                  endpointId: e.endpointId,
                  profileId: e.profileId,
                  targetHost: e.targetHost,
                  success: false,
                  authenticatedUser: null,
                  exitCode: null,
                  latencyMs: 0,
                  summary: noResultMsg,
                  rawOutput: noResultMsg,
                  testedAt: nowDoneIso,
                  command: e.command,
                  verbose: e.verbose,
                },
              };
            }
            return e;
          }),
        };
      });
    } catch (err) {
      const msg = parseBackendError(err).message;
      const nowErrIso = new Date().toISOString();
      set((s) => ({
        testingAll: false,
        testLogs: s.testLogs.map((e) => {
          if (
            e.status !== "running" ||
            !batchSeq.has(e.endpointId) ||
            isStaleForBatch(e.endpointId)
          ) {
            return e;
          }
          return {
            ...e,
            status: "error",
            result: {
              endpointId: e.endpointId,
              profileId: e.profileId,
              targetHost: e.targetHost,
              success: false,
              authenticatedUser: null,
              exitCode: null,
              latencyMs: 0,
              summary: msg,
              rawOutput: msg,
              testedAt: nowErrIso,
              command: e.command,
              verbose: e.verbose,
            },
          };
        }),
      }));
      get().addToast("error", msg);
    } finally {
      unlisten?.();
    }
  },

  inspectEndpointTest: (profileId, endpointId, targetHost) => {
    const st = get();
    const existing = st.testLogs.find((e) => e.key === endpointId);
    if (
      existing &&
      (existing.status === "running" ||
        (st.terminalOpen && st.testLogs.length >= 2) ||
        existing.verbose)
    ) {
      set({
        terminalOpen: true,
        terminalCollapsed: false,
        activeTerminalTab: endpointId,
      });
      return;
    }
    const last = st.lastTests[endpointId];
    if (!last) return;
    const profile =
      st.committedConfig.profiles.find((p) => p.id === profileId) ??
      st.draftConfig.profiles.find((p) => p.id === profileId);
    const ep = profile?.endpoints.find((e) => e.id === endpointId);
    const keyMeta = ep
      ? matchSshKeyMeta(st.keys, ep.keyId, ep.keyPath, {
          os: st.health?.os,
          homeDir: st.health?.homeDir,
        })
      : undefined;
    const entry: TestTerminalEntry = {
      key: endpointId,
      profileId,
      endpointId,
      profileName: profile?.name ?? profileId,
      profileColor: profile?.color ?? "#3b82f6",
      targetHost: last.targetHost || targetHost,
      keyPath: keyMeta?.displayPath || ep?.keyPath || ep?.keyId || "",
      keyAlgorithm: keyMeta ? keyMeta.algorithm.toUpperCase() : null,
      command: last.command || `ssh -T ${last.targetHost || targetHost}`,
      status: last.success ? "success" : "error",
      verbose: Boolean(last.verbose),
      result: last,
      startedAt: last.testedAt,
    };
    set({
      testLogs: [entry],
      terminalOpen: true,
      terminalCollapsed: false,
      activeTerminalTab: endpointId,
    });
  },

  setActiveTerminalTab: (tab) => set({ activeTerminalTab: tab, terminalCollapsed: false }),
  setTerminalCollapsed: (collapsed) => set({ terminalCollapsed: collapsed }),
  setTerminalHeight: (height) => {
    const clamped = Math.max(96, Math.min(480, Math.round(height)));
    saveTerminalHeight(clamped);
    set({
      terminalHeight: clamped,
      terminalExpandedHeight: clamped >= 240,
      terminalCollapsed: false,
    });
  },
  toggleTerminalExpandedHeight: () =>
    set((s) => {
      const nextExpanded = !s.terminalExpandedHeight;
      const nextHeight = nextExpanded ? Math.max(260, s.terminalHeight) : 156;
      saveTerminalHeight(nextHeight);
      return {
        terminalExpandedHeight: nextExpanded,
        terminalHeight: nextHeight,
        terminalCollapsed: false,
      };
    }),
  hideTestTerminal: () => set({ terminalOpen: false, terminalCollapsed: false }),
  reopenTestTerminal: () =>
    set((s) =>
      s.testLogs.length > 0 ? { terminalOpen: true, terminalCollapsed: false } : {},
    ),
  closeTestTerminal: () => set({ terminalOpen: false, terminalCollapsed: false }),
  clearTestLogs: () =>
    set({ testLogs: [], terminalOpen: false, terminalCollapsed: false, activeTerminalTab: "all" }),
}));

export function useI18n(): { locale: Locale; zh: boolean; t: Dict } {
  const language = useAppStore((s) => s.settings.language);
  const systemLocale = useAppStore((s) => s.systemLocale);
  const locale = resolveLocale(language, systemLocale);
  return { locale, zh: locale === "zh", t: dictionaries[locale] };
}
