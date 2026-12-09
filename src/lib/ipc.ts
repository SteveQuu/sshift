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
  InstalledEditor,
  LocalDirStatus,
  ManagedConfig,
  OpenTargetApp,
  PublishRepoRequest,
  PublishRepoResult,
  RawConfigFileView,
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

// Lightweight mock state strictly used only when previewing the Vite server inside a browser.
const mockState = {
  settings: {
    theme: "system",
    language: "system",
    closeBehavior: "tray",
    writeMode: "compromise",
    toolPaths: { git: null, ssh: null, sshKeygen: null, sshAdd: null },
    onboardingCompleted: true,
    scanRoots: ["~/Projects"],
    scanMaxDepth: 4,
    autoCheckUpdates: true,
  } as AppSettings,
  config: {
    protectionMode: "strict",
    defaultProfileId: null,
    managedProfileIds: ["personal", "work"],
    customRules: [],
    disabledRuleConditions: [],
    ruleOrder: [],
    profiles: [
      {
        id: "personal",
        name: "Personal GitHub",
        color: "#3b82f6",
        gitUserName: "alice",
        gitUserEmail: "alice@example.com",
        routeStrategy: "ssh_alias",
        enabled: true,
        notes: null,
        endpoints: [
          {
            id: "ep-personal",
            keyId: "id_ed25519_personal",
            keyPath: "~/.ssh/id_ed25519_personal",
            platform: "github",
            hostname: "github.com",
            port: 22,
            user: "git",
            aliases: ["github-alice"],
            isDefaultHost: true,
            identitiesOnly: true,
            useKeychain: true,
            addKeysToAgent: true,
            proxyJump: null,
            proxyCommand: null,
            customKeySettingsUrl: null,
          },
        ],
        scopes: [
          {
            id: "sc-p1",
            endpointId: "ep-personal",
            kind: "owner_group",
            values: ["alice", "OpenSourceOrg"],
            protocols: ["ssh", "scp", "https"],
            caseInsensitiveVariants: true,
            autoRewriteUrl: false,
            enabled: true,
          },
        ],
      },
      {
        id: "work",
        name: "Company GitLab",
        color: "#10b981",
        gitUserName: "bob",
        gitUserEmail: "bob@corp.example.com",
        routeStrategy: "ssh_alias",
        enabled: true,
        notes: null,
        endpoints: [
          {
            id: "ep-work",
            keyId: "id_ed25519_work",
            keyPath: "~/.ssh/id_ed25519_work",
            platform: "gitlab",
            hostname: "git.corp.example.com",
            port: 2000,
            user: "git",
            aliases: ["gitlab-corp"],
            isDefaultHost: true,
            identitiesOnly: true,
            useKeychain: true,
            addKeysToAgent: true,
            proxyJump: null,
            proxyCommand: null,
            customKeySettingsUrl: null,
          },
        ],
        scopes: [
          {
            id: "sc-w1",
            endpointId: "ep-work",
            kind: "all_host",
            values: [],
            protocols: ["ssh", "scp", "https"],
            caseInsensitiveVariants: false,
            autoRewriteUrl: false,
            enabled: true,
          },
          {
            id: "sc-w2",
            endpointId: null,
            kind: "gitdir",
            values: ["~/work/"],
            protocols: [],
            caseInsensitiveVariants: false,
            autoRewriteUrl: false,
            enabled: true,
          },
        ],
      },
    ],
  } as ManagedConfig,
  keys: [
    {
      id: "id_ed25519_personal",
      filename: "id_ed25519_personal",
      path: "/Users/demo/.ssh/id_ed25519_personal",
      displayPath: "~/.ssh/id_ed25519_personal",
      publicKeyPath: "/Users/demo/.ssh/id_ed25519_personal.pub",
      algorithm: "ed25519",
      bits: 256,
      fingerprintSha256: "SHA256:k8vQ9fDemoPersonalFingerprint1234567890",
      comment: "alice@example.com",
      publicKeyText: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIDemoPersonalKeyPreviewOnly alice@example.com",
      hasPrivateKey: true,
      permissionOk: true,
      permissionMode: "0600",
      permissionDetail: "Owner-only (0600)",
      hasPassphrase: false,
      inSshAgent: true,
      modifiedAt: new Date().toISOString(),
      referencedBy: [
        {
          profileId: "personal",
          profileName: "Personal GitHub",
          profileColor: "#3b82f6",
          endpointId: "ep-personal",
          endpointLabel: "github.com",
        },
      ],
    },
    {
      id: "id_ed25519_work",
      filename: "id_ed25519_work",
      path: "/Users/demo/.ssh/id_ed25519_work",
      displayPath: "~/.ssh/id_ed25519_work",
      publicKeyPath: "/Users/demo/.ssh/id_ed25519_work.pub",
      algorithm: "ed25519",
      bits: 256,
      fingerprintSha256: "SHA256:m4xR2nDemoWorkFingerprint0987654321",
      comment: "bob@corp.example.com",
      publicKeyText: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIDemoWorkKeyPreviewOnly bob@corp.example.com",
      hasPrivateKey: true,
      permissionOk: false,
      permissionMode: "0644",
      permissionDetail: "Too open (0644), expected 0600",
      hasPassphrase: true,
      inSshAgent: true,
      modifiedAt: new Date().toISOString(),
      referencedBy: [
        {
          profileId: "work",
          profileName: "Company GitLab",
          profileColor: "#10b981",
          endpointId: "ep-work",
          endpointLabel: "git.corp.example.com:2000",
        },
      ],
    },
  ] as SshKeyMeta[],
  snapshots: [] as SnapshotMeta[],
};

function mockBootstrap(): BootstrapPayload {
  return {
    health: {
      os: "macos",
      arch: "aarch64",
      homeDir: "/Users/demo",
      sshDir: "/Users/demo/.ssh",
      gitAvailable: true,
      gitVersion: "2.39.5",
      gitVersionSupported: true,
      gitPath: "/usr/bin/git",
      sshAvailable: true,
      sshVersion: "OpenSSH_10.2p1, LibreSSL 3.3.6",
      sshPath: "/usr/bin/ssh",
      sshKeygenAvailable: true,
      sshAgentAvailable: true,
      sshDirPermissionOk: true,
      sshDirPermissionMode: "0700",
    },
    discovery: {
      scenario: "complex_existing",
      sshConfigExists: true,
      gitconfigExists: true,
      hasSshManagedBlock: true,
      hasGitManagedBlock: true,
      globalUser: null,
      sshHosts: [
        {
          id: "mock-bastion",
          patterns: ["prod-bastion"],
          hostname: "10.0.0.10",
          user: "root",
          port: 2222,
          identityFiles: ["~/.ssh/id_ops"],
          identitiesOnly: true,
          useKeychain: false,
          addKeysToAgent: false,
          proxyJump: null,
          proxyCommand: null,
          category: "non_git_host",
          reason: "Server login user (root)",
          inManagedBlock: false,
          lineRange: { start: 0, end: 4 },
          rawText: "Host prod-bastion\n  HostName 10.0.0.10\n  User root\n  Port 2222",
          platformGuess: "custom",
        },
      ],
      gitHostCount: 2,
      nonGitHostCount: 1,
      includeIfs: [],
      keyCount: mockState.keys.length,
      otherIncludeCount: 0,
      recoveredConfig: null,
    },
    config: structuredClone(mockState.config),
    settings: structuredClone(mockState.settings),
    keys: structuredClone(mockState.keys),
    compiledRules: [
      {
        id: "r1",
        sortKey: "work::gitdir/i:~/work/",
        profileId: "work",
        profileName: "Company GitLab",
        profileColor: "#10b981",
        scopeId: "sc-w2",
        kind: "gitdir",
        condition: "gitdir/i:~/work/",
        pattern: "~/work/",
        targetPath: "~/.gitconfig.d/work",
        protocol: null,
        autoGenerated: true,
        external: false,
        enabled: true,
        orderIndex: 0,
      },
      {
        id: "r2",
        sortKey: "personal::hasconfig:remote.*.url:git@github.com:alice/**",
        profileId: "personal",
        profileName: "Personal GitHub",
        profileColor: "#3b82f6",
        scopeId: "sc-p1",
        kind: "remote_url",
        condition: "hasconfig:remote.*.url:git@github.com:alice/**",
        pattern: "git@github.com:alice/**",
        targetPath: "~/.gitconfig.d/personal",
        protocol: "scp",
        autoGenerated: true,
        external: false,
        enabled: true,
        orderIndex: 1,
      },
      {
        id: "r3",
        sortKey: "work::hasconfig:remote.*.url:ssh://git@git.corp.example.com:2000/**",
        profileId: "work",
        profileName: "Company GitLab",
        profileColor: "#10b981",
        scopeId: "sc-w1",
        kind: "remote_url",
        condition: "hasconfig:remote.*.url:ssh://git@git.corp.example.com:2000/**",
        pattern: "ssh://git@git.corp.example.com:2000/**",
        targetPath: "~/.gitconfig.d/work",
        protocol: "ssh",
        autoGenerated: true,
        external: false,
        enabled: true,
        orderIndex: 2,
      },
    ],
    externalRules: [],
    externalHosts: [
      {
        id: "mock-bastion",
        patterns: ["prod-bastion"],
        hostname: "10.0.0.10",
        user: "root",
        port: 2222,
        identityFiles: ["~/.ssh/id_ops"],
        identitiesOnly: true,
        useKeychain: false,
        addKeysToAgent: false,
        proxyJump: null,
        proxyCommand: null,
        category: "non_git_host",
        reason: "Server login user (root)",
        inManagedBlock: false,
        lineRange: { start: 0, end: 4 },
        rawText: "Host prod-bastion\n  HostName 10.0.0.10\n  User root",
        platformGuess: "custom",
      },
    ],
    issues: mockState.keys.some((k) => !k.permissionOk)
      ? [
          {
            severity: "warning",
            code: "KEY_PERMISSION_UNSAFE",
            messageZh: "密钥 id_ed25519_work 权限过宽（0644），OpenSSH 可能拒绝认证，建议在密钥页一键修复",
            messageEn: "Key id_ed25519_work has unsafe permissions (0644); fix it in the Keys view",
            profileId: "work",
            endpointId: "ep-work",
            host: "git.corp.example.com",
          },
        ]
      : [],
    baseHashes: { files: {} },
    lastTests: {
      "ep-personal": {
        endpointId: "ep-personal",
        profileId: "personal",
        targetHost: "github.com",
        success: true,
        authenticatedUser: "alice",
        exitCode: 1,
        latencyMs: 312,
        summary: "Authenticated as alice",
        rawOutput: "Hi alice! You've successfully authenticated, but GitHub does not provide shell access.",
        testedAt: new Date(Date.now() - 180000).toISOString(),
      },
    },
    systemLocale: typeof navigator !== "undefined" ? navigator.language : "zh-CN",
  };
}

export const api = {
  async bootstrap(): Promise<BootstrapPayload> {
    if (!isTauriRuntime()) return mockBootstrap();
    return invoke<BootstrapPayload>("bootstrap");
  },

  async previewApply(
    draftConfig: ManagedConfig,
    strip?: StripInstructions | null,
  ): Promise<DiffPreview> {
    if (!isTauriRuntime()) {
      const changed = JSON.stringify(draftConfig) !== JSON.stringify(mockState.config);
      return {
        files: changed
          ? [
              {
                path: "/Users/demo/.gitconfig",
                displayPath: "~/.gitconfig",
                changeKind: "modify",
                additions: 2,
                deletions: 1,
                unified: "--- a/~/.gitconfig\n+++ b/~/.gitconfig\n@@ -1,2 +1,3 @@\n # >>> SSHift managed start >>>\n-# preview mode\n+# updated in browser preview\n+# mode: " + draftConfig.protectionMode,
                lines: [
                  { kind: "hunk", oldLine: null, newLine: null, content: "@@ -1,2 +1,3 @@" },
                  { kind: "context", oldLine: 1, newLine: 1, content: "# >>> SSHift managed start >>>" },
                  { kind: "remove", oldLine: 2, newLine: null, content: "# previous config" },
                  { kind: "add", oldLine: null, newLine: 2, content: "# updated config (" + draftConfig.profiles.length + " profiles)" },
                  { kind: "add", oldLine: null, newLine: 3, content: "# protection: " + draftConfig.protectionMode },
                ],
                originalContent: "# >>> SSHift managed start >>>\n# previous config\n",
                proposedContent: "# >>> SSHift managed start >>>\n# updated config\n# protection: " + draftConfig.protectionMode + "\n",
              },
            ]
          : [],
        totalChanged: changed ? 1 : 0,
        totalAdditions: changed ? 2 : 0,
        totalDeletions: changed ? 1 : 0,
        issues: [],
        hasErrors: false,
        baseHashes: { files: {} },
        compiledRules: mockBootstrap().compiledRules,
      };
    }
    return invoke<DiffPreview>("preview_apply", { draftConfig, strip: strip ?? null });
  },

  async applyChanges(params: {
    draftConfig: ManagedConfig;
    expectedHashes: FileHashes;
    reason: string;
    strip?: StripInstructions | null;
    completeOnboarding?: boolean;
  }): Promise<ApplyResult> {
    if (!isTauriRuntime()) {
      mockState.config = structuredClone(params.draftConfig);
      if (params.completeOnboarding) mockState.settings.onboardingCompleted = true;
      const snapId = `mock-${Date.now()}`;
      mockState.snapshots.unshift({
        id: snapId,
        createdAt: new Date().toISOString(),
        reason: params.reason,
        files: [
          {
            relativeName: "gitconfig",
            originalPath: "/Users/demo/.gitconfig",
            displayPath: "~/.gitconfig",
            existed: true,
            sha256: "demo",
          },
        ],
      });
      return {
        snapshotId: snapId,
        appliedFiles: ["~/.ssh/config", "~/.gitconfig"],
        newHashes: { files: {} },
        config: structuredClone(mockState.config),
      };
    }
    return invoke<ApplyResult>("apply_changes", {
      draftConfig: params.draftConfig,
      expectedHashes: params.expectedHashes,
      reason: params.reason,
      strip: params.strip ?? null,
      completeOnboarding: params.completeOnboarding ?? null,
    });
  },

  async enterReadOnlyMode(completeOnboarding: boolean): Promise<ManagedConfig> {
    if (!isTauriRuntime()) {
      mockState.config.protectionMode = "read_only";
      if (completeOnboarding) mockState.settings.onboardingCompleted = true;
      return structuredClone(mockState.config);
    }
    return invoke<ManagedConfig>("enter_read_only_mode", { completeOnboarding });
  },

  async listKeys(draftConfig?: ManagedConfig): Promise<SshKeyMeta[]> {
    if (!isTauriRuntime()) return structuredClone(mockState.keys);
    return invoke<SshKeyMeta[]>("list_keys", { draftConfig: draftConfig ?? null });
  },

  async generateKey(request: GenerateKeyRequest): Promise<SshKeyMeta> {
    if (!isTauriRuntime()) {
      const created: SshKeyMeta = {
        id: request.filename,
        filename: request.filename,
        path: `/Users/demo/.ssh/${request.filename}`,
        displayPath: `~/.ssh/${request.filename}`,
        publicKeyPath: `/Users/demo/.ssh/${request.filename}.pub`,
        algorithm: request.algorithm,
        bits: request.algorithm === "rsa" ? request.bits ?? 4096 : 256,
        fingerprintSha256: `SHA256:mock${Math.random().toString(36).slice(2, 14)}`,
        comment: request.comment,
        publicKeyText: `ssh-${request.algorithm} AAAAC3NzaC1lZDI1NTE5MockGenerated ${request.comment}`,
        hasPrivateKey: true,
        permissionOk: true,
        permissionMode: "0600",
        permissionDetail: "Owner-only (0600)",
        hasPassphrase: Boolean(request.passphrase),
        inSshAgent: request.addToAgent && !request.passphrase,
        modifiedAt: new Date().toISOString(),
        referencedBy: [],
      };
      mockState.keys.push(created);
      return created;
    }
    return invoke<SshKeyMeta>("generate_key", { request });
  },

  async fixKeyPermissions(keyId: string): Promise<SshKeyMeta[]> {
    if (!isTauriRuntime()) {
      mockState.keys = mockState.keys.map((k) =>
        k.id === keyId
          ? { ...k, permissionOk: true, permissionMode: "0600", permissionDetail: "Owner-only (0600)" }
          : k,
      );
      return structuredClone(mockState.keys);
    }
    return invoke<SshKeyMeta[]>("fix_key_permissions", { keyId });
  },

  async deleteKey(
    keyId: string,
    confirmFilename: string,
    draftConfig?: ManagedConfig,
  ): Promise<SshKeyMeta[]> {
    if (!isTauriRuntime()) {
      mockState.keys = mockState.keys.filter((k) => k.id !== keyId);
      return structuredClone(mockState.keys);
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
  ): Promise<SshTestResult> {
    if (!isTauriRuntime()) {
      await new Promise((r) => setTimeout(r, 450));
      return {
        endpointId,
        profileId,
        targetHost,
        success: true,
        authenticatedUser: "demo",
        exitCode: 1,
        latencyMs: 245,
        summary: `Authenticated to ${targetHost} (browser mock)`,
        rawOutput: `Hi demo! Mock ssh -T response for ${targetHost}`,
        testedAt: new Date().toISOString(),
      };
    }
    return invoke<SshTestResult>("test_endpoint_ssh", { profileId, endpointId, targetHost });
  },

  async testAllEndpointsSsh(): Promise<SshTestResult[]> {
    if (!isTauriRuntime()) {
      await new Promise((r) => setTimeout(r, 600));
      return mockState.config.profiles.flatMap((p) =>
        p.endpoints.map((ep) => ({
          endpointId: ep.id,
          profileId: p.id,
          targetHost: ep.isDefaultHost ? ep.hostname : ep.aliases[0] || ep.hostname,
          success: true,
          authenticatedUser: p.gitUserName,
          exitCode: 0,
          latencyMs: 180 + Math.floor(Math.random() * 180),
          summary: `Authenticated as ${p.gitUserName} (browser mock)`,
          rawOutput: `Mock ssh -T OK for ${ep.hostname}`,
          testedAt: new Date().toISOString(),
        })),
      );
    }
    return invoke<SshTestResult[]>("test_all_endpoints_ssh");
  },

  async detectSshOwner(params: {
    hostname: string;
    port: number;
    user: string;
    keyPath: string;
    proxyJump?: string | null;
    proxyCommand?: string | null;
  }): Promise<SshTestResult> {
    if (!isTauriRuntime()) {
      await new Promise((r) => setTimeout(r, 500));
      return {
        endpointId: "probe",
        profileId: "probe",
        targetHost: params.hostname,
        success: true,
        authenticatedUser: "alice",
        exitCode: 1,
        latencyMs: 240,
        summary: "Authenticated as alice (browser mock)",
        rawOutput: "Hi alice! You've successfully authenticated, but GitHub does not provide shell access.",
        testedAt: new Date().toISOString(),
      };
    }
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
    if (!isTauriRuntime()) {
      const hitWork = input.includes("corp") || input.includes("work");
      const hitPersonal = input.includes("github.com") && input.includes("alice");
      const prof = hitWork
        ? draftConfig.profiles.find((p) => p.id === "work")
        : hitPersonal
          ? draftConfig.profiles.find((p) => p.id === "personal")
          : undefined;
      return {
        input,
        detectedKind: input.includes("://") || input.includes("@") ? "remote_url" : "gitdir",
        extractedHost: hitWork ? "git.corp.example.com" : hitPersonal ? "github.com" : null,
        hits: prof
          ? [
              {
                rule: mockBootstrap().compiledRules[hitWork ? 2 : 1],
                effectiveName: prof.gitUserName,
                effectiveEmail: prof.gitUserEmail,
                isWinner: true,
              },
            ]
          : [],
        winnerProfileId: prof?.id ?? null,
        winnerName: prof?.gitUserName ?? null,
        winnerEmail: prof?.gitUserEmail ?? null,
        fallbackUsed: false,
        blockedByStrict: !prof && draftConfig.protectionMode === "strict",
        hasConflict: false,
        sshResolved: prof
          ? {
              inputHost: prof.endpoints[0]?.hostname ?? "",
              hostname: prof.endpoints[0]?.hostname ?? null,
              port: prof.endpoints[0]?.port ?? 22,
              user: "git",
              identityFiles: [prof.endpoints[0]?.keyPath ?? ""],
              identitiesOnly: true,
            }
          : null,
      };
    }
    return invoke<RouteTestResult>("test_route_match", { input, draftConfig });
  },

  async getRawConfigFiles(): Promise<RawConfigFileView[]> {
    if (!isTauriRuntime()) {
      return [
        {
          id: "ssh_config",
          path: "/Users/demo/.ssh/config",
          displayPath: "~/.ssh/config",
          exists: true,
          hasManagedBlock: true,
          sha256: "demo",
          fullContent:
            "Host prod-bastion\n    HostName 10.0.0.10\n    User root\n    Port 2222\n\n# >>> SSHift managed start (do not edit manually) >>>\nHost github.com github-alice\n    HostName github.com\n    User git\n    IdentityFile ~/.ssh/id_ed25519_personal\n    IdentitiesOnly yes\n# <<< SSHift managed end <<<\n",
          segments: [
            {
              kind: "external",
              startLine: 1,
              content: "Host prod-bastion\n    HostName 10.0.0.10\n    User root\n    Port 2222",
            },
            {
              kind: "managed",
              startLine: 6,
              content:
                "# >>> SSHift managed start (do not edit manually) >>>\nHost github.com github-alice\n    HostName github.com\n    User git\n    IdentityFile ~/.ssh/id_ed25519_personal\n    IdentitiesOnly yes\n# <<< SSHift managed end <<<",
            },
          ],
        },
      ];
    }
    return invoke<RawConfigFileView[]>("get_raw_config_files");
  },

  async listInstalledEditors(): Promise<InstalledEditor[]> {
    if (!isTauriRuntime()) {
      return [
        { id: "default", name: "Default" },
        { id: "vscode", name: "VS Code" },
        { id: "cursor", name: "Cursor" },
      ];
    }
    return invoke<InstalledEditor[]>("list_installed_editors");
  },

  async openConfigFileExternal(
    path: string,
    reveal = false,
    editorId?: string | null,
  ): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke<void>("open_config_file_external", {
      path,
      reveal,
      editorId: editorId ?? null,
    });
  },

  async getSnapshots(): Promise<SnapshotMeta[]> {
    if (!isTauriRuntime()) return structuredClone(mockState.snapshots);
    return invoke<SnapshotMeta[]>("get_snapshots");
  },

  async getSnapshotStorage(): Promise<SnapshotStorageInfo> {
    if (!isTauriRuntime()) {
      return {
        dirPath: "/Users/demo/Library/Application Support/com.sshift.desktop/snapshots",
        displayPath: "~/Library/Application Support/com.sshift.desktop/snapshots",
        count: mockState.snapshots.length,
        maxCount: 50,
        totalBytes: mockState.snapshots.length * 1024,
      };
    }
    return invoke<SnapshotStorageInfo>("get_snapshot_storage");
  },

  async deleteSnapshotItem(snapshotId: string): Promise<void> {
    if (!isTauriRuntime()) {
      mockState.snapshots = mockState.snapshots.filter((s) => s.id !== snapshotId);
      return;
    }
    return invoke<void>("delete_snapshot_item", { snapshotId });
  },

  async clearAllSnapshots(keepLatest = 0): Promise<number> {
    if (!isTauriRuntime()) {
      const removed = Math.max(0, mockState.snapshots.length - keepLatest);
      mockState.snapshots = mockState.snapshots.slice(0, keepLatest);
      return removed;
    }
    return invoke<number>("clear_all_snapshots", { keepLatest });
  },

  async openSnapshotsDir(): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke<void>("open_snapshots_dir");
  },

  async previewSnapshotRollback(snapshotId: string): Promise<FileDiff[]> {
    if (!isTauriRuntime()) return [];
    return invoke<FileDiff[]>("preview_snapshot_rollback", { snapshotId });
  },

  async applySnapshotRollback(snapshotId: string): Promise<SnapshotMeta> {
    if (!isTauriRuntime()) {
      return {
        id: `backup-${Date.now()}`,
        createdAt: new Date().toISOString(),
        reason: `Pre-rollback backup before ${snapshotId}`,
        files: [],
      };
    }
    return invoke<SnapshotMeta>("apply_snapshot_rollback", { snapshotId });
  },

  async updateSettings(settings: AppSettings): Promise<AppSettings> {
    if (!isTauriRuntime()) {
      mockState.settings = structuredClone(settings);
      return structuredClone(settings);
    }
    return invoke<AppSettings>("update_settings", { settings });
  },

  async quitApp(): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke<void>("quit_app");
  },

  async isUpdaterConfigured(): Promise<boolean> {
    if (!isTauriRuntime()) return false;
    return invoke<boolean>("is_updater_configured");
  },

  async setUpdateRestartPending(pending: boolean): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke<void>("set_update_restart_pending", { pending });
  },

  // ── Phase 2 IPC ──────────────────────────────────────────────────────────

  async scanRepos(params?: {
    roots?: string[];
    maxDepth?: number;
    draftConfig?: ManagedConfig;
  }): Promise<ScanReposResult> {
    if (!isTauriRuntime()) {
      await new Promise((r) => setTimeout(r, 250));
      const roots = params?.roots ?? mockState.settings.scanRoots;
      if (roots.length === 0) {
        return {
          repos: [],
          scannedRoots: [],
          skippedDirs: 0,
          durationMs: 12,
          mergeSuggestions: [],
          profileRepoCounts: {},
          keyRepoCounts: {},
        };
      }
      return {
        repos: [
          {
            path: "/Users/demo/Projects/sshift",
            displayPath: "~/Projects/sshift",
            name: "sshift",
            rootDir: "~/Projects",
            isWorktree: false,
            remotes: [
              {
                name: "origin",
                url: "git@github-alice:alice/sshift.git",
                pushUrl: null,
                protocol: "scp",
                host: "github-alice",
                resolvedHostname: "github.com",
                resolvedPort: 22,
                resolvedUser: "git",
                resolvedKeyPath: "~/.ssh/id_ed25519_personal",
                resolvedKeyId: "id_ed25519_personal",
                identitiesOnly: true,
                matchedProfileIds: ["personal"],
                winnerProfileId: "personal",
              },
              {
                name: "upstream",
                url: "https://github.com/OpenSourceOrg/sshift.git",
                pushUrl: null,
                protocol: "https",
                host: "github.com",
                resolvedHostname: null,
                resolvedPort: null,
                resolvedUser: null,
                resolvedKeyPath: null,
                resolvedKeyId: null,
                identitiesOnly: false,
                matchedProfileIds: ["personal"],
                winnerProfileId: "personal",
              },
            ],
            effectiveName: "alice",
            effectiveEmail: "alice@example.com",
            nameOrigin: "~/.gitconfig.d/personal",
            emailOrigin: "~/.gitconfig.d/personal",
            localName: null,
            localEmail: null,
            localSshCommand: null,
            identitySource: "rule",
            matchedProfileId: "personal",
            matchedProfileName: "Personal GitHub",
            matchedProfileColor: "#3b82f6",
            winningRuleCondition: "hasconfig:remote.*.url:git@github-alice:alice/**",
            resolvedKeyIds: ["id_ed25519_personal"],
            hasConflict: false,
            conflictProfileIds: [],
            sshIdentityMismatch: false,
            sshMismatchDetail: null,
          },
          {
            path: "/Users/demo/Projects/corp-api",
            displayPath: "~/Projects/corp-api",
            name: "corp-api",
            rootDir: "~/Projects",
            isWorktree: false,
            remotes: [
              {
                name: "origin",
                url: "ssh://git@git.corp.example.com:2000/team/corp-api.git",
                pushUrl: null,
                protocol: "ssh",
                host: "git.corp.example.com",
                resolvedHostname: "git.corp.example.com",
                resolvedPort: 2000,
                resolvedUser: "git",
                resolvedKeyPath: "~/.ssh/id_ed25519_work",
                resolvedKeyId: "id_ed25519_work",
                identitiesOnly: true,
                matchedProfileIds: ["work"],
                winnerProfileId: "work",
              },
            ],
            effectiveName: "old-bob",
            effectiveEmail: "old-bob@corp.example.com",
            nameOrigin: ".git/config",
            emailOrigin: ".git/config",
            localName: "old-bob",
            localEmail: "old-bob@corp.example.com",
            localSshCommand: null,
            identitySource: "local_override",
            matchedProfileId: "work",
            matchedProfileName: "Company GitLab",
            matchedProfileColor: "#10b981",
            winningRuleCondition: "hasconfig:remote.*.url:ssh://git@git.corp.example.com:2000/**",
            resolvedKeyIds: ["id_ed25519_work"],
            hasConflict: false,
            conflictProfileIds: [],
            sshIdentityMismatch: false,
            sshMismatchDetail: null,
          },
          {
            path: "/Users/demo/Projects/scratch-lab",
            displayPath: "~/Projects/scratch-lab",
            name: "scratch-lab",
            rootDir: "~/Projects",
            isWorktree: false,
            remotes: [],
            effectiveName: null,
            effectiveEmail: null,
            nameOrigin: null,
            emailOrigin: null,
            localName: null,
            localEmail: null,
            localSshCommand: null,
            identitySource: "missing",
            matchedProfileId: null,
            matchedProfileName: null,
            matchedProfileColor: null,
            winningRuleCondition: null,
            resolvedKeyIds: [],
            hasConflict: false,
            conflictProfileIds: [],
            sshIdentityMismatch: false,
            sshMismatchDetail: null,
          },
        ],
        scannedRoots: roots,
        skippedDirs: 18,
        durationMs: 42,
        mergeSuggestions: [],
        profileRepoCounts: { personal: 1, work: 1 },
        keyRepoCounts: { id_ed25519_personal: 1, id_ed25519_work: 1 },
      };
    }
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
    if (!isTauriRuntime()) {
      const prof = mockState.config.profiles.find((p) => p.id === params.profileId);
      const alias = params.preferredAlias || prof?.endpoints[0]?.aliases[0] || prof?.endpoints[0]?.hostname || "github.com";
      return params.repoPaths.map((rp) => {
        const name = rp.split("/").pop() || rp;
        return {
          repoPath: rp,
          repoName: name,
          remoteName: params.remoteName,
          oldUrl: `git@github.com:demo/${name}.git`,
          newUrl: params.preferSshScheme ? `ssh://git@${alias}/demo/${name}.git` : `git@${alias}:demo/${name}.git`,
          canRewrite: true,
          reason: null,
        };
      });
    }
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
    if (!isTauriRuntime()) {
      return {
        total: params.repoPaths.length,
        succeeded: params.repoPaths.length,
        failed: 0,
        items: params.repoPaths.map((rp) => ({
          repoPath: rp,
          success: true,
          detail: "Updated (browser preview)",
        })),
      };
    }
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
      return {
        total: repoPaths.length,
        succeeded: repoPaths.length,
        failed: 0,
        items: repoPaths.map((rp) => ({
          repoPath: rp,
          success: true,
          detail: "Cleared local override (browser preview)",
        })),
      };
    }
    return invoke<BatchRepoActionResult>("clear_repos_local_override", {
      repoPaths,
      clearSshCommand,
    });
  },

  async openRepoExternal(repoPath: string, target: OpenTargetApp): Promise<void> {
    if (!isTauriRuntime()) return;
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
    if (!isTauriRuntime()) {
      const m = params.rawUrl.trim().match(/[:/]([^/:]+\/[^/]+?)(?:\.git)?$/);
      const slug = m?.[1] ?? null;
      const dir = slug?.split("/").pop() ?? null;
      const pid = params.profileId || mockState.config.profiles[0]?.id || null;
      const prof = mockState.config.profiles.find((p) => p.id === pid);
      const alias = params.preferredAlias || prof?.endpoints[0]?.aliases[0] || "github.com";
      return {
        rawUrl: params.rawUrl,
        valid: Boolean(slug),
        detectedProtocol: params.rawUrl.startsWith("https") ? "https" : "scp",
        originalHost: "github.com",
        originalPort: null,
        repoPathSlug: slug,
        suggestedDirName: dir,
        suggestedProfileId: pid,
        rewrittenUrl: slug
          ? params.preferSshScheme
            ? `ssh://git@${alias}/${slug}.git`
            : `git@${alias}:${slug}.git`
          : null,
        targetAliasUsed: alias,
      };
    }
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
    if (!isTauriRuntime()) {
      await new Promise((r) => setTimeout(r, 700));
      const sample = (await api.scanRepos()).repos[0];
      return {
        targetPath: `${request.parentDir}/${request.folderName}`,
        cloneUrl: request.cloneUrl,
        durationMs: 700,
        repo: { ...sample, name: request.folderName, displayPath: `${request.parentDir}/${request.folderName}` },
      };
    }
    return invoke<SmartCloneResult>("run_smart_clone", { request });
  },

  async onCloneProgress(cb: (ev: CloneProgressEvent) => void): Promise<UnlistenFn> {
    if (!isTauriRuntime()) return () => {};
    return listen<CloneProgressEvent>("clone-progress", (e) => cb(e.payload));
  },

  async inspectLocalDirForPublish(dirPath: string): Promise<LocalDirStatus> {
    if (!isTauriRuntime()) {
      return {
        path: dirPath,
        displayPath: dirPath,
        exists: Boolean(dirPath.trim()),
        isDir: Boolean(dirPath.trim()),
        isGitRepo: false,
        hasOrigin: false,
        originUrl: null,
        currentBranch: null,
        hasCommits: false,
        hasUncommittedChanges: false,
        hasGitignore: true,
        hasHeavyUnignoredDir: false,
      };
    }
    return invoke<LocalDirStatus>("inspect_local_dir_for_publish", { dirPath });
  },

  async runPublishRepo(request: PublishRepoRequest): Promise<PublishRepoResult> {
    if (!isTauriRuntime()) {
      await new Promise((r) => setTimeout(r, 600));
      const sample = (await api.scanRepos()).repos[0];
      return {
        dirPath: request.dirPath,
        remoteUrl: request.remoteUrl,
        branch: request.branch,
        initialized: true,
        committed: !request.bindOnly,
        pushed: !request.bindOnly,
        usedLocalIdentity: false,
        durationMs: 600,
        repo: { ...sample, displayPath: request.dirPath },
      };
    }
    return invoke<PublishRepoResult>("run_publish_repo", { request });
  },

  async onPublishProgress(cb: (ev: CloneProgressEvent) => void): Promise<UnlistenFn> {
    if (!isTauriRuntime()) return () => {};
    return listen<CloneProgressEvent>("publish-progress", (e) => cb(e.payload));
  },

  // ── Phase 3 IPC: JSON Rule Pack ──────────────────────────────────────────

  async exportRulePackJson(draftConfig?: ManagedConfig): Promise<string> {
    if (!isTauriRuntime()) {
      const cfg = draftConfig ?? mockState.config;
      return JSON.stringify(
        {
          schema: "sshift.rule-pack.v1",
          exportedAt: new Date().toISOString(),
          appVersion: "0.1.0",
          protectionMode: cfg.protectionMode,
          defaultProfileId: cfg.defaultProfileId,
          profiles: cfg.profiles,
          customRules: cfg.customRules,
          ruleOrder: cfg.ruleOrder,
        },
        null,
        2,
      );
    }
    return invoke<string>("export_rule_pack_json", {
      draftConfig: draftConfig ?? null,
    });
  },

  async saveRulePackFile(targetPath: string, draftConfig?: ManagedConfig): Promise<string> {
    if (!isTauriRuntime()) return targetPath;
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
    if (!isTauriRuntime()) {
      const parsed = JSON.parse(params.rawJson || "{}");
      if (!String(parsed.schema || "").startsWith("sshift.rule-pack.")) {
        throw { code: "VALIDATION_ERROR", message: "Invalid rule pack schema" };
      }
      const incoming = Array.isArray(parsed.profiles) ? parsed.profiles : [];
      const cur = structuredClone(params.draftConfig ?? mockState.config);
      const next =
        params.mode === "replace"
          ? { ...cur, profiles: incoming, customRules: parsed.customRules ?? [] }
          : { ...cur, profiles: [...cur.profiles, ...incoming] };
      return {
        nextConfig: next,
        packExportedAt: parsed.exportedAt ?? new Date().toISOString(),
        packAppVersion: parsed.appVersion ?? "0.1.0",
        totalInPack: incoming.length,
        addedProfiles: incoming.map((p: { name?: string; id?: string }) => p.name || p.id || "profile"),
        skippedProfiles: [],
        renamedProfiles: [],
        addedCustomRules: Array.isArray(parsed.customRules) ? parsed.customRules.length : 0,
      };
    }
    return invoke<RulePackImportPlan>("preview_rule_pack_import", {
      rawJson: params.rawJson ?? null,
      filePath: params.filePath ?? null,
      mode: params.mode,
      draftConfig: params.draftConfig ?? null,
    });
  },
};
