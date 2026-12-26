import type { UnlistenFn } from "@tauri-apps/api/event";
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
  ScannedRepo,
  SmartCloneRequest,
  SmartCloneResult,
  SnapshotMeta,
  SnapshotStorageInfo,
  SshKeyMeta,
  SshTestResult,
  StripInstructions,
} from "@/types/models";
import { buildSshCommandPreview } from "@/lib/utils";

// Lightweight mock state strictly used when previewing the Vite dev server inside a browser.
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
    sshHosts: [],
    keyPurposes: {},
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
          platform: "github",
        },
      ],
      hostReferences: [],
      externalHostReferences: [],
      declaredPurpose: "git",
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
          platform: "gitlab",
        },
      ],
      hostReferences: [],
      externalHostReferences: [],
      declaredPurpose: "git",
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

function makeFallbackScannedRepo(opts: {
  path: string;
  name: string;
  rootDir: string;
  remoteUrl: string;
  profileId: string | null;
  endpointId: string | null;
  useSshCommand: boolean;
  persistLocalSshCommand?: boolean;
}): ScannedRepo {
  const profile = opts.profileId
    ? mockState.config.profiles.find((p) => p.id === opts.profileId) ?? null
    : null;
  const endpoint = profile
    ? (opts.endpointId ? profile.endpoints.find((ep) => ep.id === opts.endpointId) : null) ??
      profile.endpoints[0] ??
      null
    : null;
  const sshCmd =
    opts.useSshCommand && opts.persistLocalSshCommand && endpoint?.keyPath
      ? buildSshCommandPreview(endpoint.keyPath, endpoint.port) || null
      : null;

  return {
    path: opts.path,
    displayPath: opts.path,
    name: opts.name,
    rootDir: opts.rootDir,
    isWorktree: false,
    remotes: opts.remoteUrl
      ? [
          {
            name: "origin",
            url: opts.remoteUrl,
            pushUrl: null,
            protocol: opts.remoteUrl.startsWith("https")
              ? "https"
              : opts.remoteUrl.startsWith("ssh://")
                ? "ssh"
                : "scp",
            host: endpoint?.hostname ?? "github.com",
            resolvedHostname: endpoint?.hostname ?? null,
            resolvedPort: endpoint?.port ?? null,
            resolvedUser: endpoint?.user ?? null,
            resolvedKeyPath: endpoint?.keyPath ?? null,
            resolvedKeyId: endpoint?.keyId ?? null,
            identitiesOnly: endpoint?.identitiesOnly ?? true,
            matchedProfileIds: profile ? [profile.id] : [],
            winnerProfileId: profile?.id ?? null,
          },
        ]
      : [],
    effectiveName: profile?.gitUserName ?? null,
    effectiveEmail: profile?.gitUserEmail ?? null,
    nameOrigin: profile ? `~/.gitconfig.d/${profile.id}` : null,
    emailOrigin: profile ? `~/.gitconfig.d/${profile.id}` : null,
    localName: null,
    localEmail: null,
    localSshCommand: sshCmd,
    identitySource: profile ? "rule" : "missing",
    matchedProfileId: profile?.id ?? null,
    matchedProfileName: profile?.name ?? null,
    matchedProfileColor: profile?.color ?? null,
    winningRuleCondition: null,
    resolvedKeyIds: endpoint?.keyId ? [endpoint.keyId] : [],
    hasConflict: false,
    conflictProfileIds: [],
    sshIdentityMismatch: false,
    sshMismatchDetail: null,
  };
}

export const mockApi = {
  async bootstrap(): Promise<BootstrapPayload> {
    return mockBootstrap();
  },

  async previewApply(
    draftConfig: ManagedConfig,
    _strip?: StripInstructions | null,
  ): Promise<DiffPreview> {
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
              unified:
                "--- a/~/.gitconfig\n+++ b/~/.gitconfig\n@@ -1,2 +1,3 @@\n # >>> SSHift managed start >>>\n-# preview mode\n+# updated in browser preview\n+# mode: " +
                draftConfig.protectionMode,
              lines: [
                { kind: "hunk", oldLine: null, newLine: null, content: "@@ -1,2 +1,3 @@" },
                { kind: "context", oldLine: 1, newLine: 1, content: "# >>> SSHift managed start >>>" },
                { kind: "remove", oldLine: 2, newLine: null, content: "# previous config" },
                {
                  kind: "add",
                  oldLine: null,
                  newLine: 2,
                  content: "# updated config (" + draftConfig.profiles.length + " profiles)",
                },
                {
                  kind: "add",
                  oldLine: null,
                  newLine: 3,
                  content: "# protection: " + draftConfig.protectionMode,
                },
              ],
              originalContent: "# >>> SSHift managed start >>>\n# previous config\n",
              proposedContent:
                "# >>> SSHift managed start >>>\n# updated config\n# protection: " +
                draftConfig.protectionMode +
                "\n",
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
  },

  async applyChanges(params: {
    draftConfig: ManagedConfig;
    expectedHashes: FileHashes;
    reason: string;
    strip?: StripInstructions | null;
    completeOnboarding?: boolean;
  }): Promise<ApplyResult> {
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
  },

  async enterReadOnlyMode(completeOnboarding: boolean): Promise<ManagedConfig> {
    mockState.config.protectionMode = "read_only";
    if (completeOnboarding) mockState.settings.onboardingCompleted = true;
    return structuredClone(mockState.config);
  },

  async listKeys(_draftConfig?: ManagedConfig): Promise<SshKeyMeta[]> {
    return structuredClone(mockState.keys);
  },

  async generateKey(request: GenerateKeyRequest): Promise<SshKeyMeta> {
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
      hostReferences: [],
      externalHostReferences: [],
      declaredPurpose: request.purpose ?? null,
    };
    if (request.purpose) {
      mockState.config.keyPurposes[created.filename] = request.purpose;
    }
    mockState.keys.push(created);
    return created;
  },

  async importKey(request: ImportKeyRequest): Promise<ImportKeyResult> {
    const imported: SshKeyMeta = {
      id: request.filename,
      filename: request.filename,
      path: `/Users/demo/.ssh/${request.filename}`,
      displayPath: `~/.ssh/${request.filename}`,
      publicKeyPath: `/Users/demo/.ssh/${request.filename}.pub`,
      algorithm: "ed25519",
      bits: 256,
      fingerprintSha256: `SHA256:mockImport${Math.random().toString(36).slice(2, 12)}`,
      comment: "",
      publicKeyText: `ssh-ed25519 AAAAC3NzaC1lZDI1NTE5MockImported`,
      hasPrivateKey: true,
      permissionOk: true,
      permissionMode: "0600",
      permissionDetail: "Owner-only (0600)",
      hasPassphrase: false,
      inSshAgent: false,
      modifiedAt: new Date().toISOString(),
      referencedBy: [],
      hostReferences: [],
      externalHostReferences: [],
      declaredPurpose: request.purpose ?? null,
    };
    if (request.purpose) {
      mockState.config.keyPurposes[imported.filename] = request.purpose;
    }
    mockState.keys.push(imported);
    return {
      key: imported,
      keys: structuredClone(mockState.keys),
      copiedSiblingPub: false,
      generatedPub: true,
      needsPassphraseForPub: false,
    };
  },

  async renameKey(keyId: string, newFilename: string): Promise<RenameKeyResult> {
    mockState.keys = mockState.keys.map((k) =>
      k.id === keyId
        ? {
            ...k,
            id: newFilename,
            filename: newFilename,
            path: `/Users/demo/.ssh/${newFilename}`,
            displayPath: `~/.ssh/${newFilename}`,
            publicKeyPath: k.publicKeyPath ? `/Users/demo/.ssh/${newFilename}.pub` : null,
          }
        : k,
    );
    if (mockState.config.keyPurposes[keyId]) {
      mockState.config.keyPurposes[newFilename] = mockState.config.keyPurposes[keyId];
      delete mockState.config.keyPurposes[keyId];
    }
    return {
      config: structuredClone(mockState.config),
      keys: structuredClone(mockState.keys),
      updatedEndpoints: 0,
      updatedHosts: 0,
      updatedSigning: 0,
      snapshotId: null,
    };
  },

  async readPublicKey(keyId: string): Promise<string | null> {
    const found = mockState.keys.find((k) => k.id === keyId);
    return found?.publicKeyText ?? null;
  },

  async regeneratePublicKey(
    request: RegeneratePublicKeyRequest,
  ): Promise<RegeneratePublicKeyResult> {
    const existing = mockState.keys.find((k) => k.id === request.keyId);
    if (existing?.publicKeyText) {
      return {
        publicKeyText: existing.publicKeyText,
        publicKeyPath: `~/.ssh/${request.keyId}.pub`,
        alreadyExisted: true,
        keys: structuredClone(mockState.keys),
      };
    }
    const comment = request.comment?.trim() || existing?.comment || "";
    const pubText = comment
      ? `ssh-ed25519 AAAAC3NzaC1lZDI1NTE5MockRestored ${comment}`
      : "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5MockRestored";
    mockState.keys = mockState.keys.map((k) =>
      k.id === request.keyId
        ? {
            ...k,
            publicKeyPath: `/Users/demo/.ssh/${request.keyId}.pub`,
            publicKeyText: pubText,
            comment,
          }
        : k,
    );
    return {
      publicKeyText: pubText,
      publicKeyPath: `~/.ssh/${request.keyId}.pub`,
      alreadyExisted: false,
      keys: structuredClone(mockState.keys),
    };
  },

  async setKeyPurpose(keyId: string, purpose: KeyPurpose | null): Promise<ManagedConfig> {
    if (purpose) {
      mockState.config.keyPurposes[keyId] = purpose;
    } else {
      delete mockState.config.keyPurposes[keyId];
    }
    mockState.keys = mockState.keys.map((k) =>
      k.id === keyId ? { ...k, declaredPurpose: purpose } : k,
    );
    return structuredClone(mockState.config);
  },

  async openSshHostTerminal(_hostId: string): Promise<void> {
    return;
  },

  async testSshHost(hostId: string, verbose = false): Promise<SshTestResult> {
    await new Promise((r) => setTimeout(r, 350));
    const host = mockState.config.sshHosts.find((h) => h.id === hostId);
    const alias = host?.alias ?? hostId;
    return {
      endpointId: hostId,
      profileId: "ssh_host",
      targetHost: alias,
      success: true,
      authenticatedUser: null,
      exitCode: 0,
      latencyMs: 120,
      summary: "SSH key authentication succeeded (browser mock)",
      rawOutput: verbose
        ? `OpenSSH_9.9p1 (browser mock)\ndebug1: Connecting to ${alias}...\ndebug1: Authentication succeeded (publickey).`
        : "",
      testedAt: new Date().toISOString(),
      command: `ssh ${verbose ? "-Tv" : "-T"} ${alias} true`,
      verbose,
    };
  },

  async resetKnownHostKey(req: {
    hostname: string;
    port?: number | null;
    alias?: string | null;
    offendingHost?: string | null;
  }): Promise<string[]> {
    if (mockState.config.protectionMode === "read_only") {
      throw new Error(
        JSON.stringify({
          code: "READ_ONLY_MODE",
          message: "Currently in Read-Only Protection Mode",
        }),
      );
    }
    const target =
      req.port && req.port !== 22 ? `[${req.hostname}]:${req.port}` : req.hostname;
    return [target];
  },

  async fixKeyPermissions(keyId: string): Promise<SshKeyMeta[]> {
    mockState.keys = mockState.keys.map((k) =>
      k.id === keyId
        ? { ...k, permissionOk: true, permissionMode: "0600", permissionDetail: "Owner-only (0600)" }
        : k,
    );
    return structuredClone(mockState.keys);
  },

  async deleteKey(
    keyId: string,
    _confirmFilename: string,
    _draftConfig?: ManagedConfig,
  ): Promise<SshKeyMeta[]> {
    mockState.keys = mockState.keys.filter((k) => k.id !== keyId);
    return structuredClone(mockState.keys);
  },

  async testEndpointSsh(
    profileId: string,
    endpointId: string,
    targetHost: string,
    verbose = false,
  ): Promise<SshTestResult> {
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
      rawOutput: verbose
        ? `OpenSSH_9.9p1 (browser mock)\ndebug1: Offering public key...\nHi demo! You've successfully authenticated, but ${targetHost} does not provide shell access.`
        : `Hi demo! You've successfully authenticated, but ${targetHost} does not provide shell access.`,
      testedAt: new Date().toISOString(),
      command: `ssh ${verbose ? "-Tv" : "-T"} ${targetHost}`,
      verbose,
    };
  },

  async testAllEndpointsSsh(): Promise<SshTestResult[]> {
    await new Promise((r) => setTimeout(r, 600));
    return mockState.config.profiles.flatMap((p) =>
      p.endpoints.map((ep) => {
        const target = ep.isDefaultHost ? ep.hostname : ep.aliases[0] || ep.hostname;
        return {
          endpointId: ep.id,
          profileId: p.id,
          targetHost: target,
          success: true,
          authenticatedUser: p.gitUserName,
          exitCode: 1,
          latencyMs: 180 + Math.floor(Math.random() * 180),
          summary: `Authenticated as ${p.gitUserName} (browser mock)`,
          rawOutput: `Hi ${p.gitUserName}! You've successfully authenticated, but ${ep.hostname} does not provide shell access.`,
          testedAt: new Date().toISOString(),
          command: `ssh -T ${target}`,
          verbose: false,
        };
      }),
    );
  },

  async detectSshOwner(params: {
    hostname: string;
    port: number;
    user: string;
    keyPath: string;
    proxyJump?: string | null;
    proxyCommand?: string | null;
  }): Promise<SshTestResult> {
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
  },

  async testRouteMatch(input: string, draftConfig: ManagedConfig): Promise<RouteTestResult> {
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
  },

  async getRawConfigFiles(): Promise<RawConfigFileView[]> {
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
  },

  async listInstalledEditors(): Promise<InstalledEditor[]> {
    return [
      { id: "default", name: "Default" },
      { id: "vscode", name: "VS Code" },
      { id: "cursor", name: "Cursor" },
    ];
  },

  async listInstalledTerminals(): Promise<InstalledTerminal[]> {
    return [
      { id: "terminal", name: "Terminal" },
      { id: "iterm2", name: "iTerm2" },
      { id: "warp", name: "Warp" },
    ];
  },

  async openConfigFileExternal(
    _path: string,
    _reveal = false,
    _editorId?: string | null,
  ): Promise<void> {},

  async getSnapshots(): Promise<SnapshotMeta[]> {
    return structuredClone(mockState.snapshots);
  },

  async getSnapshotStorage(): Promise<SnapshotStorageInfo> {
    return {
      dirPath: "/Users/demo/Library/Application Support/com.sshift.desktop/snapshots",
      displayPath: "~/Library/Application Support/com.sshift.desktop/snapshots",
      count: mockState.snapshots.length,
      maxCount: 50,
      totalBytes: mockState.snapshots.length * 1024,
    };
  },

  async deleteSnapshotItem(snapshotId: string): Promise<void> {
    mockState.snapshots = mockState.snapshots.filter((s) => s.id !== snapshotId);
  },

  async clearAllSnapshots(keepLatest = 0): Promise<number> {
    const removed = Math.max(0, mockState.snapshots.length - keepLatest);
    mockState.snapshots = mockState.snapshots.slice(0, keepLatest);
    return removed;
  },

  async openSnapshotsDir(): Promise<void> {},

  async previewSnapshotRollback(_snapshotId: string): Promise<FileDiff[]> {
    return [];
  },

  async applySnapshotRollback(snapshotId: string): Promise<SnapshotMeta> {
    return {
      id: `backup-${Date.now()}`,
      createdAt: new Date().toISOString(),
      reason: `Pre-rollback backup before ${snapshotId}`,
      files: [],
    };
  },

  async updateSettings(settings: AppSettings): Promise<AppSettings> {
    mockState.settings = structuredClone(settings);
    return structuredClone(settings);
  },

  async quitApp(): Promise<void> {},

  async isUpdaterConfigured(): Promise<boolean> {
    return false;
  },

  async setUpdateRestartPending(_pending: boolean): Promise<void> {},

  async scanRepos(params?: {
    roots?: string[];
    maxDepth?: number;
    draftConfig?: ManagedConfig;
  }): Promise<ScanReposResult> {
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
    const prof = mockState.config.profiles.find((p) => p.id === params.profileId);
    const alias =
      params.preferredAlias ||
      prof?.endpoints[0]?.aliases[0] ||
      prof?.endpoints[0]?.hostname ||
      "github.com";
    return params.repoPaths.map((rp) => {
      const name = rp.split("/").pop() || rp;
      return {
        repoPath: rp,
        repoName: name,
        remoteName: params.remoteName,
        oldUrl: `git@github.com:demo/${name}.git`,
        newUrl: params.preferSshScheme
          ? `ssh://git@${alias}/demo/${name}.git`
          : `git@${alias}:demo/${name}.git`,
        canRewrite: true,
        reason: null,
      };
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
  },

  async clearReposLocalOverride(
    repoPaths: string[],
    _clearSshCommand = true,
  ): Promise<BatchRepoActionResult> {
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
  },

  async openRepoExternal(_repoPath: string, _target: OpenTargetApp): Promise<void> {},

  async previewSmartClone(params: {
    rawUrl: string;
    profileId?: string | null;
    endpointId?: string | null;
    preferredAlias?: string | null;
    preferSshScheme?: boolean;
    draftConfig?: ManagedConfig;
  }): Promise<CloneUrlPreview> {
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
  },

  async runSmartClone(request: SmartCloneRequest): Promise<SmartCloneResult> {
    await new Promise((r) => setTimeout(r, 700));
    const targetPath = `${request.parentDir}/${request.folderName}`;
    const sample = (await mockApi.scanRepos()).repos[0];
    const repo = sample
      ? {
          ...sample,
          path: targetPath,
          name: request.folderName,
          displayPath: targetPath,
        }
      : makeFallbackScannedRepo({
          path: targetPath,
          name: request.folderName,
          rootDir: request.parentDir,
          remoteUrl: request.cloneUrl,
          profileId: request.profileId,
          endpointId: request.endpointId,
          useSshCommand: request.useSshCommand,
        });
    return {
      targetPath,
      cloneUrl: request.cloneUrl,
      durationMs: 700,
      repo,
    };
  },

  async onCloneProgress(_cb: (ev: CloneProgressEvent) => void): Promise<UnlistenFn> {
    return () => {};
  },

  async inspectLocalDirForPublish(dirPath: string): Promise<LocalDirStatus> {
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
  },

  async runPublishRepo(request: PublishRepoRequest): Promise<PublishRepoResult> {
    await new Promise((r) => setTimeout(r, 600));
    const sample = (await mockApi.scanRepos()).repos[0];
    const dirName = request.dirPath.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || request.dirPath;
    const repo = sample
      ? {
          ...sample,
          path: request.dirPath,
          name: dirName,
          displayPath: request.dirPath,
        }
      : makeFallbackScannedRepo({
          path: request.dirPath,
          name: dirName,
          rootDir: request.dirPath,
          remoteUrl: request.remoteUrl,
          profileId: request.profileId,
          endpointId: request.endpointId,
          useSshCommand: request.useSshCommand,
          persistLocalSshCommand: true,
        });
    return {
      dirPath: request.dirPath,
      remoteUrl: request.remoteUrl,
      branch: request.branch,
      initialized: true,
      committed: !request.bindOnly,
      pushed: !request.bindOnly,
      usedLocalIdentity: false,
      durationMs: 600,
      repo,
    };
  },

  async onPublishProgress(_cb: (ev: CloneProgressEvent) => void): Promise<UnlistenFn> {
    return () => {};
  },

  async exportRulePackJson(draftConfig?: ManagedConfig): Promise<string> {
    const cfg = draftConfig ?? mockState.config;
    return JSON.stringify(
      {
        schema: "sshift.rule-pack.v1",
        exportedAt: new Date().toISOString(),
        appVersion: __APP_VERSION__,
        protectionMode: cfg.protectionMode,
        defaultProfileId: cfg.defaultProfileId,
        profiles: cfg.profiles,
        customRules: cfg.customRules,
        ruleOrder: cfg.ruleOrder,
      },
      null,
      2,
    );
  },

  async saveRulePackFile(targetPath: string, _draftConfig?: ManagedConfig): Promise<string> {
    return targetPath;
  },

  async previewRulePackImport(params: {
    rawJson?: string | null;
    filePath?: string | null;
    mode: RulePackImportMode;
    draftConfig?: ManagedConfig;
  }): Promise<RulePackImportPlan> {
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
      packAppVersion: parsed.appVersion ?? __APP_VERSION__,
      totalInPack: incoming.length,
      addedProfiles: incoming.map((p: { name?: string; id?: string }) => p.name || p.id || "profile"),
      skippedProfiles: [],
      renamedProfiles: [],
      addedCustomRules: Array.isArray(parsed.customRules) ? parsed.customRules.length : 0,
    };
  },
};
