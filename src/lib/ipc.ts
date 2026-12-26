import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { isTauriRuntime } from "@/lib/utils";
import type {
  AppSettings,
  ApplyResult,
  BatchRepoActionResult,
  BootstrapPayload,
  CloneProgressEvent,
  CloneUrlPreview,
  DiffPreview,
  FileDiff,
  FileHashes,
  GenerateKeyRequest,
  ImportKeyRequest,
  ImportKeyResult,
  InstalledEditor,
  InstalledTerminal,
  KeyPurpose,
  LocalDirStatus,
  ManagedConfig,
  OpenTargetApp,
  PublishRepoRequest,
  PublishRepoResult,
  RawConfigFileView,
  RegeneratePublicKeyRequest,
  RegeneratePublicKeyResult,
  RenameKeyResult,
  RepoSwitchMode,
  RewriteUrlPreview,
  RouteTestResult,
  RulePackImportMode,
  RulePackImportPlan,
  ScanReposResult,
  SmartCloneRequest,
  SmartCloneResult,
  SnapshotMeta,
  SnapshotStorageInfo,
  SshKeyMeta,
  SshTestResult,
  StripInstructions,
} from "@/types/models";

type MockApi = typeof import("@/lib/mockIpc").mockApi;
let mockApiPromise: Promise<MockApi> | null = null;

function getMockApi(): Promise<MockApi> {
  if (import.meta.env.DEV) {
    if (!mockApiPromise) {
      mockApiPromise = import("@/lib/mockIpc").then((m) => m.mockApi);
    }
    return mockApiPromise;
  }
  return Promise.reject(new Error("Desktop runtime required"));
}

export const api = {
  async bootstrap(): Promise<BootstrapPayload> {
    if (!isTauriRuntime()) return (await getMockApi()).bootstrap();
    return invoke<BootstrapPayload>("bootstrap");
  },

  async previewApply(
    draftConfig: ManagedConfig,
    strip?: StripInstructions | null,
  ): Promise<DiffPreview> {
    if (!isTauriRuntime()) return (await getMockApi()).previewApply(draftConfig, strip);
    return invoke<DiffPreview>("preview_apply", { draftConfig, strip: strip ?? null });
  },

  async applyChanges(params: {
    draftConfig: ManagedConfig;
    expectedHashes: FileHashes;
    reason: string;
    strip?: StripInstructions | null;
    completeOnboarding?: boolean;
  }): Promise<ApplyResult> {
    if (!isTauriRuntime()) return (await getMockApi()).applyChanges(params);
    return invoke<ApplyResult>("apply_changes", {
      draftConfig: params.draftConfig,
      expectedHashes: params.expectedHashes,
      reason: params.reason,
      strip: params.strip ?? null,
      completeOnboarding: params.completeOnboarding ?? null,
    });
  },

  async enterReadOnlyMode(completeOnboarding: boolean): Promise<ManagedConfig> {
    if (!isTauriRuntime()) return (await getMockApi()).enterReadOnlyMode(completeOnboarding);
    return invoke<ManagedConfig>("enter_read_only_mode", { completeOnboarding });
  },

  async listKeys(draftConfig?: ManagedConfig): Promise<SshKeyMeta[]> {
    if (!isTauriRuntime()) return (await getMockApi()).listKeys(draftConfig);
    return invoke<SshKeyMeta[]>("list_keys", { draftConfig: draftConfig ?? null });
  },

  async generateKey(request: GenerateKeyRequest): Promise<SshKeyMeta> {
    if (!isTauriRuntime()) return (await getMockApi()).generateKey(request);
    return invoke<SshKeyMeta>("generate_key", { request });
  },

  async importKey(request: ImportKeyRequest): Promise<ImportKeyResult> {
    if (!isTauriRuntime()) return (await getMockApi()).importKey(request);
    return invoke<ImportKeyResult>("import_key", { request });
  },

  async renameKey(keyId: string, newFilename: string): Promise<RenameKeyResult> {
    if (!isTauriRuntime()) return (await getMockApi()).renameKey(keyId, newFilename);
    return invoke<RenameKeyResult>("rename_key", { keyId, newFilename });
  },

  async readPublicKey(keyId: string): Promise<string | null> {
    if (!isTauriRuntime()) return (await getMockApi()).readPublicKey(keyId);
    return invoke<string | null>("read_public_key", { keyId });
  },

  async regeneratePublicKey(
    request: RegeneratePublicKeyRequest,
  ): Promise<RegeneratePublicKeyResult> {
    if (!isTauriRuntime()) return (await getMockApi()).regeneratePublicKey(request);
    return invoke<RegeneratePublicKeyResult>("regenerate_public_key", { request });
  },

  async setKeyPurpose(keyId: string, purpose: KeyPurpose | null): Promise<ManagedConfig> {
    if (!isTauriRuntime()) return (await getMockApi()).setKeyPurpose(keyId, purpose);
    return invoke<ManagedConfig>("set_key_purpose", { keyId, purpose });
  },

  async openSshHostTerminal(hostId: string): Promise<void> {
    if (!isTauriRuntime()) return (await getMockApi()).openSshHostTerminal(hostId);
    return invoke<void>("open_ssh_host_terminal", { hostId });
  },

  async testSshHost(hostId: string, verbose = false): Promise<SshTestResult> {
    if (!isTauriRuntime()) return (await getMockApi()).testSshHost(hostId, verbose);
    return invoke<SshTestResult>("test_ssh_host", { hostId, verbose });
  },

  async resetKnownHostKey(req: {
    hostname: string;
    port?: number | null;
    alias?: string | null;
    offendingHost?: string | null;
  }): Promise<string[]> {
    if (!isTauriRuntime()) return (await getMockApi()).resetKnownHostKey(req);
    return invoke<string[]>("reset_known_host_key", {
      hostname: req.hostname,
      port: req.port ?? null,
      alias: req.alias ?? null,
      offendingHost: req.offendingHost ?? null,
    });
  },

  async fixKeyPermissions(keyId: string): Promise<SshKeyMeta[]> {
    if (!isTauriRuntime()) return (await getMockApi()).fixKeyPermissions(keyId);
    return invoke<SshKeyMeta[]>("fix_key_permissions", { keyId });
  },

  async deleteKey(
    keyId: string,
    confirmFilename: string,
    draftConfig?: ManagedConfig,
  ): Promise<SshKeyMeta[]> {
    if (!isTauriRuntime()) {
      return (await getMockApi()).deleteKey(keyId, confirmFilename, draftConfig);
    }
    return invoke<SshKeyMeta[]>("delete_key", {
      keyId,
      confirmFilename,
      draftConfig: draftConfig ?? null,
    });
  },

  async testEndpointSsh(
    profileId: string,
    endpointId: string,
    targetHost: string,
    verbose = false,
  ): Promise<SshTestResult> {
    if (!isTauriRuntime()) {
      return (await getMockApi()).testEndpointSsh(profileId, endpointId, targetHost, verbose);
    }
    return invoke<SshTestResult>("test_endpoint_ssh", {
      profileId,
      endpointId,
      targetHost,
      verbose,
    });
  },

  async testAllEndpointsSsh(): Promise<SshTestResult[]> {
    if (!isTauriRuntime()) return (await getMockApi()).testAllEndpointsSsh();
    return invoke<SshTestResult[]>("test_all_endpoints_ssh");
  },

  async onSshTestProgress(cb: (res: SshTestResult) => void): Promise<UnlistenFn> {
    if (!isTauriRuntime()) return () => {};
    return listen<SshTestResult>("ssh-test-progress", (e) => cb(e.payload));
  },

  async detectSshOwner(params: {
    hostname: string;
    port: number;
    user: string;
    keyPath: string;
    proxyJump?: string | null;
    proxyCommand?: string | null;
  }): Promise<SshTestResult> {
    if (!isTauriRuntime()) return (await getMockApi()).detectSshOwner(params);
    return invoke<SshTestResult>("detect_ssh_owner", {
      hostname: params.hostname,
      port: params.port,
      user: params.user,
      keyPath: params.keyPath,
      proxyJump: params.proxyJump ?? null,
      proxyCommand: params.proxyCommand ?? null,
    });
  },

  async testRouteMatch(input: string, draftConfig: ManagedConfig): Promise<RouteTestResult> {
    if (!isTauriRuntime()) return (await getMockApi()).testRouteMatch(input, draftConfig);
    return invoke<RouteTestResult>("test_route_match", { input, draftConfig });
  },

  async getRawConfigFiles(): Promise<RawConfigFileView[]> {
    if (!isTauriRuntime()) return (await getMockApi()).getRawConfigFiles();
    return invoke<RawConfigFileView[]>("get_raw_config_files");
  },

  async listInstalledEditors(): Promise<InstalledEditor[]> {
    if (!isTauriRuntime()) return (await getMockApi()).listInstalledEditors();
    return invoke<InstalledEditor[]>("list_installed_editors");
  },

  async listInstalledTerminals(): Promise<InstalledTerminal[]> {
    if (!isTauriRuntime()) return (await getMockApi()).listInstalledTerminals();
    return invoke<InstalledTerminal[]>("list_installed_terminals");
  },

  async openConfigFileExternal(
    path: string,
    reveal = false,
    editorId?: string | null,
  ): Promise<void> {
    if (!isTauriRuntime()) {
      return (await getMockApi()).openConfigFileExternal(path, reveal, editorId);
    }
    return invoke<void>("open_config_file_external", {
      path,
      reveal,
      editorId: editorId ?? null,
    });
  },

  async getSnapshots(): Promise<SnapshotMeta[]> {
    if (!isTauriRuntime()) return (await getMockApi()).getSnapshots();
    return invoke<SnapshotMeta[]>("get_snapshots");
  },

  async getSnapshotStorage(): Promise<SnapshotStorageInfo> {
    if (!isTauriRuntime()) return (await getMockApi()).getSnapshotStorage();
    return invoke<SnapshotStorageInfo>("get_snapshot_storage");
  },

  async deleteSnapshotItem(snapshotId: string): Promise<void> {
    if (!isTauriRuntime()) return (await getMockApi()).deleteSnapshotItem(snapshotId);
    return invoke<void>("delete_snapshot_item", { snapshotId });
  },

  async clearAllSnapshots(keepLatest = 0): Promise<number> {
    if (!isTauriRuntime()) return (await getMockApi()).clearAllSnapshots(keepLatest);
    return invoke<number>("clear_all_snapshots", { keepLatest });
  },

  async openSnapshotsDir(): Promise<void> {
    if (!isTauriRuntime()) return (await getMockApi()).openSnapshotsDir();
    return invoke<void>("open_snapshots_dir");
  },

  async previewSnapshotRollback(snapshotId: string): Promise<FileDiff[]> {
    if (!isTauriRuntime()) return (await getMockApi()).previewSnapshotRollback(snapshotId);
    return invoke<FileDiff[]>("preview_snapshot_rollback", { snapshotId });
  },

  async applySnapshotRollback(snapshotId: string): Promise<SnapshotMeta> {
    if (!isTauriRuntime()) return (await getMockApi()).applySnapshotRollback(snapshotId);
    return invoke<SnapshotMeta>("apply_snapshot_rollback", { snapshotId });
  },

  async updateSettings(settings: AppSettings): Promise<AppSettings> {
    if (!isTauriRuntime()) return (await getMockApi()).updateSettings(settings);
    return invoke<AppSettings>("update_settings", { settings });
  },

  async quitApp(): Promise<void> {
    if (!isTauriRuntime()) return (await getMockApi()).quitApp();
    return invoke<void>("quit_app");
  },

  async isUpdaterConfigured(): Promise<boolean> {
    if (!isTauriRuntime()) return (await getMockApi()).isUpdaterConfigured();
    return invoke<boolean>("is_updater_configured");
  },

  async setUpdateRestartPending(pending: boolean): Promise<void> {
    if (!isTauriRuntime()) return (await getMockApi()).setUpdateRestartPending(pending);
    return invoke<void>("set_update_restart_pending", { pending });
  },

  // ── Phase 2 IPC ──────────────────────────────────────────────────────────

  async scanRepos(params?: {
    roots?: string[];
    maxDepth?: number;
    draftConfig?: ManagedConfig;
  }): Promise<ScanReposResult> {
    if (!isTauriRuntime()) return (await getMockApi()).scanRepos(params);
    return invoke<ScanReposResult>("scan_repos", {
      roots: params?.roots ?? null,
      maxDepth: params?.maxDepth ?? null,
      draftConfig: params?.draftConfig ?? null,
    });
  },

  async previewRepoRewrite(params: {
    repoPaths: string[];
    remoteName: string;
    profileId: string;
    endpointId?: string | null;
    preferredAlias?: string | null;
    preferSshScheme?: boolean;
    draftConfig?: ManagedConfig;
  }): Promise<RewriteUrlPreview[]> {
    if (!isTauriRuntime()) return (await getMockApi()).previewRepoRewrite(params);
    return invoke<RewriteUrlPreview[]>("preview_repo_rewrite", {
      repoPaths: params.repoPaths,
      remoteName: params.remoteName,
      profileId: params.profileId,
      endpointId: params.endpointId ?? null,
      preferredAlias: params.preferredAlias ?? null,
      preferSshScheme: params.preferSshScheme ?? false,
      draftConfig: params.draftConfig ?? null,
    });
  },

  async switchReposAccount(params: {
    repoPaths: string[];
    mode: RepoSwitchMode;
    remoteName?: string;
    profileId: string;
    endpointId?: string | null;
    preferredAlias?: string | null;
    preferSshScheme?: boolean;
    writeSshCommand?: boolean;
    draftConfig?: ManagedConfig;
  }): Promise<BatchRepoActionResult> {
    if (!isTauriRuntime()) return (await getMockApi()).switchReposAccount(params);
    return invoke<BatchRepoActionResult>("switch_repos_account", {
      repoPaths: params.repoPaths,
      mode: params.mode,
      remoteName: params.remoteName ?? "origin",
      profileId: params.profileId,
      endpointId: params.endpointId ?? null,
      preferredAlias: params.preferredAlias ?? null,
      preferSshScheme: params.preferSshScheme ?? false,
      writeSshCommand: params.writeSshCommand ?? false,
      draftConfig: params.draftConfig ?? null,
    });
  },

  async clearReposLocalOverride(
    repoPaths: string[],
    clearSshCommand = true,
  ): Promise<BatchRepoActionResult> {
    if (!isTauriRuntime()) {
      return (await getMockApi()).clearReposLocalOverride(repoPaths, clearSshCommand);
    }
    return invoke<BatchRepoActionResult>("clear_repos_local_override", {
      repoPaths,
      clearSshCommand,
    });
  },

  async openRepoExternal(repoPath: string, target: OpenTargetApp): Promise<void> {
    if (!isTauriRuntime()) return (await getMockApi()).openRepoExternal(repoPath, target);
    return invoke<void>("open_repo_external", { repoPath, target });
  },

  async previewSmartClone(params: {
    rawUrl: string;
    profileId?: string | null;
    endpointId?: string | null;
    preferredAlias?: string | null;
    preferSshScheme?: boolean;
    draftConfig?: ManagedConfig;
  }): Promise<CloneUrlPreview> {
    if (!isTauriRuntime()) return (await getMockApi()).previewSmartClone(params);
    return invoke<CloneUrlPreview>("preview_smart_clone", {
      rawUrl: params.rawUrl,
      profileId: params.profileId ?? null,
      endpointId: params.endpointId ?? null,
      preferredAlias: params.preferredAlias ?? null,
      preferSshScheme: params.preferSshScheme ?? false,
      draftConfig: params.draftConfig ?? null,
    });
  },

  async runSmartClone(request: SmartCloneRequest): Promise<SmartCloneResult> {
    if (!isTauriRuntime()) return (await getMockApi()).runSmartClone(request);
    return invoke<SmartCloneResult>("run_smart_clone", { request });
  },

  async onCloneProgress(cb: (ev: CloneProgressEvent) => void): Promise<UnlistenFn> {
    if (!isTauriRuntime()) return (await getMockApi()).onCloneProgress(cb);
    return listen<CloneProgressEvent>("clone-progress", (e) => cb(e.payload));
  },

  async inspectLocalDirForPublish(dirPath: string): Promise<LocalDirStatus> {
    if (!isTauriRuntime()) return (await getMockApi()).inspectLocalDirForPublish(dirPath);
    return invoke<LocalDirStatus>("inspect_local_dir_for_publish", { dirPath });
  },

  async runPublishRepo(request: PublishRepoRequest): Promise<PublishRepoResult> {
    if (!isTauriRuntime()) return (await getMockApi()).runPublishRepo(request);
    return invoke<PublishRepoResult>("run_publish_repo", { request });
  },

  async onPublishProgress(cb: (ev: CloneProgressEvent) => void): Promise<UnlistenFn> {
    if (!isTauriRuntime()) return (await getMockApi()).onPublishProgress(cb);
    return listen<CloneProgressEvent>("publish-progress", (e) => cb(e.payload));
  },

  // ── Phase 3 IPC: JSON Rule Pack ──────────────────────────────────────────

  async exportRulePackJson(draftConfig?: ManagedConfig): Promise<string> {
    if (!isTauriRuntime()) return (await getMockApi()).exportRulePackJson(draftConfig);
    return invoke<string>("export_rule_pack_json", {
      draftConfig: draftConfig ?? null,
    });
  },

  async saveRulePackFile(targetPath: string, draftConfig?: ManagedConfig): Promise<string> {
    if (!isTauriRuntime()) return (await getMockApi()).saveRulePackFile(targetPath, draftConfig);
    return invoke<string>("save_rule_pack_file", {
      targetPath,
      draftConfig: draftConfig ?? null,
    });
  },

  async previewRulePackImport(params: {
    rawJson?: string | null;
    filePath?: string | null;
    mode: RulePackImportMode;
    draftConfig?: ManagedConfig;
  }): Promise<RulePackImportPlan> {
    if (!isTauriRuntime()) return (await getMockApi()).previewRulePackImport(params);
    return invoke<RulePackImportPlan>("preview_rule_pack_import", {
      rawJson: params.rawJson ?? null,
      filePath: params.filePath ?? null,
      mode: params.mode,
      draftConfig: params.draftConfig ?? null,
    });
  },
};
