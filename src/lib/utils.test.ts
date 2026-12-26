import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  buildSshCopyIdCmd,
  buildSshDirectLoginCmd,
  deduplicateKeyFilename,
  diagnoseSshTestResult,
  isEndpointSynced,
  keyRefMatchesKey,
  matchSshKeyMeta,
  matchesEndpointInsteadOf,
  mergeDuplicateEndpoints,
  normalizeGitdirPath,
  validateKeyFilename,
} from "@/lib/utils";
import type { MatchScope, Profile, SshEndpoint, SshKeyMeta, SshTestResult } from "@/types/models";

function makeEndpoint(overrides: Partial<SshEndpoint> = {}): SshEndpoint {
  return {
    id: "ep-1",
    keyId: "id_ed25519_work",
    keyPath: "~/.ssh/id_ed25519_work",
    platform: "github",
    hostname: "github.com",
    port: 22,
    user: "git",
    aliases: ["github-work"],
    isDefaultHost: false,
    identitiesOnly: true,
    useKeychain: false,
    addKeysToAgent: false,
    proxyJump: null,
    proxyCommand: null,
    customKeySettingsUrl: null,
    ...overrides,
  };
}

function makeScope(overrides: Partial<MatchScope> = {}): MatchScope {
  return {
    id: "sc-1",
    endpointId: "ep-1",
    kind: "owner_group",
    values: ["acme"],
    protocols: ["ssh", "scp", "https"],
    caseInsensitiveVariants: false,
    autoRewriteUrl: true,
    enabled: true,
    ...overrides,
  };
}

function makeProfile(overrides: Partial<Profile> = {}): Profile {
  return {
    id: "work",
    name: "Work",
    color: "#3b82f6",
    gitUserName: "Alice",
    gitUserEmail: "alice@acme.io",
    routeStrategy: "ssh_alias",
    enabled: true,
    endpoints: [makeEndpoint()],
    scopes: [makeScope()],
    notes: null,
    ...overrides,
  };
}

function makeKeyMeta(overrides: Partial<SshKeyMeta> = {}): SshKeyMeta {
  return {
    id: "id_ed25519",
    filename: "id_ed25519",
    path: "/Users/alice/.ssh/id_ed25519",
    displayPath: "~/.ssh/id_ed25519",
    publicKeyPath: "/Users/alice/.ssh/id_ed25519.pub",
    algorithm: "ed25519",
    bits: 256,
    fingerprintSha256: "SHA256:abc",
    comment: "alice@example.com",
    publicKeyText: "ssh-ed25519 AAAA alice@example.com",
    hasPrivateKey: true,
    permissionOk: true,
    permissionMode: "0600",
    permissionDetail: "ok",
    hasPassphrase: false,
    inSshAgent: false,
    modifiedAt: null,
    referencedBy: [],
    hostReferences: [],
    externalHostReferences: [],
    declaredPurpose: null,
    ...overrides,
  };
}

describe("validateKeyFilename", () => {
  it("accepts clean ASCII key names", () => {
    assert.equal(validateKeyFilename("id_ed25519"), null);
    assert.equal(validateKeyFilename("id_ed25519_work-github_2026"), null);
    assert.equal(validateKeyFilename("deploy.key-v2"), null);
    assert.equal(validateKeyFilename("  id_rsa_prod  "), null);
  });

  it("rejects empty or whitespace-only names", () => {
    assert.equal(validateKeyFilename(""), "empty");
    assert.equal(validateKeyFilename("   \t  "), "empty");
  });

  it("rejects spaces, path traversal, leading/trailing dots, .pub suffix, and control chars", () => {
    const invalidNames = [
      "my key",
      "id\ted25519",
      "../id_ed25519",
      "sub/id_ed25519",
      "sub\\id_ed25519",
      "a..b",
      ".hidden",
      "trailing.",
      "id_ed25519.pub",
      "id_ed25519.PUB",
      "id_ed25519.Pub",
      'bad"quote',
      "bad:colon",
      "bad*star",
      "bad?mark",
      "bad<angle>",
      "bad|pipe",
      "null\x00byte",
      "ctrl\x1fchar",
      "del\x7fchar",
    ];
    for (const name of invalidNames) {
      assert.equal(validateKeyFilename(name), "invalid", `expected invalid for ${JSON.stringify(name)}`);
    }
  });

  it("rejects OpenSSH and Windows reserved filenames case-insensitively", () => {
    const reserved = [
      "config",
      "CONFIG",
      "known_hosts",
      "authorized_keys",
      "readme.md",
      "CON",
      "con",
      "con.key",
      "PRN",
      "AUX",
      "NUL",
      "nul.txt",
      "COM1",
      "com9",
      "com1.bak",
      "LPT1",
      "lpt9.pem",
    ];
    for (const name of reserved) {
      assert.equal(validateKeyFilename(name), "reserved", `expected reserved for ${JSON.stringify(name)}`);
    }
  });
});

describe("deduplicateKeyFilename", () => {
  it("returns base name untouched when unused and non-reserved", () => {
    assert.equal(deduplicateKeyFilename("id_ed25519_work", ["id_ed25519"]), "id_ed25519_work");
    assert.equal(deduplicateKeyFilename("", []), "id_ed25519");
  });

  it("avoids case-insensitive collisions and increments existing numeric suffixes", () => {
    assert.equal(
      deduplicateKeyFilename("ID_ED25519_WORK", ["id_ed25519_work"]),
      "ID_ED25519_WORK_2",
    );
    assert.equal(
      deduplicateKeyFilename("id_ed25519_work_2", ["id_ed25519_work_2", "id_ed25519_work_3"]),
      "id_ed25519_work_4",
    );
    assert.equal(deduplicateKeyFilename("config", []), "config_2");
  });
});

describe("normalizeGitdirPath", () => {
  it("normalizes slashes, trims quotes, appends trailing slash, and preserves trailing *", () => {
    assert.equal(normalizeGitdirPath(""), "");
    assert.equal(normalizeGitdirPath('  "~/work/acme"  '), "~/work/acme/");
    assert.equal(normalizeGitdirPath("C:\\Users\\alice\\repos"), "C:/Users/alice/repos/");
    assert.equal(normalizeGitdirPath("~/work/"), "~/work/");
    assert.equal(normalizeGitdirPath("~/work/*"), "~/work/*");
    assert.equal(normalizeGitdirPath('  "C:\\work\\**" '), "C:/work/**");
  });
});

describe("buildSshDirectLoginCmd & buildSshCopyIdCmd", () => {
  it("builds portable ssh login commands with tilde-preserving quoting, ports, and ProxyJump", () => {
    assert.equal(
      buildSshDirectLoginCmd({
        keyPath: "~/.ssh/id_ed25519",
        user: "ubuntu",
        hostname: "10.0.0.5",
        port: 22,
      }),
      "ssh -i ~/.ssh/id_ed25519 ubuntu@10.0.0.5",
    );

    assert.equal(
      buildSshDirectLoginCmd({
        keyPath: "~/.ssh/my corp key",
        user: "deploy",
        hostname: "prod.example.com",
        port: 2222,
        proxyJump: "jump@bastion.corp",
      }),
      'ssh -i ~/".ssh/my corp key" -p 2222 -J jump@bastion.corp deploy@prod.example.com',
    );

    assert.equal(
      buildSshDirectLoginCmd({
        keyPath: "/opt/my keys/$prod",
        hostname: "",
      }),
      'ssh -i "/opt/my keys/\\$prod" root@',
    );
  });

  it("builds portable ssh-copy-id commands with fallback placeholder host and custom ports", () => {
    assert.equal(
      buildSshCopyIdCmd({
        pubPath: "~/.ssh/id_ed25519.pub",
      }),
      "ssh-copy-id -i ~/.ssh/id_ed25519.pub root@<server-ip>",
    );

    assert.equal(
      buildSshCopyIdCmd({
        pubPath: "~/.ssh/team key.pub",
        user: "ops",
        hostname: "192.168.1.10",
        port: 2200,
      }),
      'ssh-copy-id -i ~/".ssh/team key.pub" -p 2200 ops@192.168.1.10',
    );
  });
});

describe("keyRefMatchesKey & matchSshKeyMeta", () => {
  const localKey = makeKeyMeta({
    id: "id_ed25519",
    filename: "id_ed25519",
    path: "/Users/alice/.ssh/id_ed25519",
    displayPath: "~/.ssh/id_ed25519",
  });

  it("matches by displayPath, full path, env-var home prefixes, and homeDir expansion", () => {
    assert.equal(keyRefMatchesKey(localKey, "", "~/.ssh/id_ed25519"), true);
    assert.equal(keyRefMatchesKey(localKey, "", "/Users/alice/.ssh/id_ed25519"), true);
    assert.equal(keyRefMatchesKey(localKey, "", "$HOME/.ssh/id_ed25519"), true);
    assert.equal(keyRefMatchesKey(localKey, "", "${HOME}/.ssh/id_ed25519"), true);
    assert.equal(keyRefMatchesKey(localKey, "", "%USERPROFILE%\\.ssh\\id_ed25519"), true);

    const winStyleKey = makeKeyMeta({
      id: "id_ed25519",
      path: "/Users/alice/.ssh/id_ed25519",
      displayPath: "/Users/alice/.ssh/id_ed25519",
    });
    assert.equal(
      keyRefMatchesKey(winStyleKey, "", "~/.ssh/id_ed25519", { homeDir: "/Users/alice" }),
      true,
    );
  });

  it("NEVER collides an external key path with ~/.ssh/<same-basename> even when keyId matches", () => {
    assert.equal(
      keyRefMatchesKey(localKey, "id_ed25519", "/opt/corp/id_ed25519", {
        caseInsensitive: true,
        homeDir: "/Users/alice",
      }),
      false,
    );
    assert.equal(
      matchSshKeyMeta([localKey], "id_ed25519", "/opt/corp/id_ed25519", {
        os: "macos",
        homeDir: "/Users/alice",
      }),
      undefined,
    );
  });

  it("falls back to keyId only when keyPath is empty and respects OS case sensitivity", () => {
    assert.equal(keyRefMatchesKey(localKey, "id_ed25519", ""), true);
    assert.equal(
      matchSshKeyMeta([localKey], "", "~/.ssh/ID_ED25519", { os: "linux" }),
      undefined,
    );
    assert.equal(
      matchSshKeyMeta([localKey], "", "~/.ssh/ID_ED25519", { os: "macos" })?.id,
      "id_ed25519",
    );
  });
});

describe("matchesEndpointInsteadOf", () => {
  it("matches SCP and SSH URLs for owner_group while rejecting non-matching orgs and HTTPS", () => {
    const ep = makeEndpoint({
      id: "ep-gh",
      hostname: "github.com",
      port: 22,
      user: "git",
      aliases: ["github-acme"],
    });
    const profile = makeProfile({
      endpoints: [ep],
      scopes: [
        makeScope({
          endpointId: ep.id,
          kind: "owner_group",
          values: ["Acme"],
          protocols: ["ssh", "scp", "https"],
          caseInsensitiveVariants: false,
          autoRewriteUrl: true,
        }),
      ],
    });

    assert.equal(matchesEndpointInsteadOf("git@github.com:Acme/web.git", profile, ep), true);
    assert.equal(matchesEndpointInsteadOf("ssh://git@github.com/Acme/web.git", profile, ep), true);
    // Different org or prefix-only collision must NOT match
    assert.equal(matchesEndpointInsteadOf("git@github.com:other-org/web.git", profile, ep), false);
    assert.equal(matchesEndpointInsteadOf("git@github.com:AcmeCorp/web.git", profile, ep), false);
    // Case sensitivity respected when caseInsensitiveVariants is false
    assert.equal(matchesEndpointInsteadOf("git@github.com:acme/web.git", profile, ep), false);
    // HTTPS URLs do not match SSH/SCP insteadOf prefixes
    assert.equal(matchesEndpointInsteadOf("https://github.com/Acme/web.git", profile, ep), false);

    // Enabling caseInsensitiveVariants matches lowercase variant too
    profile.scopes[0].caseInsensitiveVariants = true;
    assert.equal(matchesEndpointInsteadOf("git@github.com:acme/web.git", profile, ep), true);
  });

  it("handles custom SSH ports and single_repo scopes, and returns false for all_host / alias_only", () => {
    const ep = makeEndpoint({
      id: "ep-gl",
      hostname: "git.corp.internal",
      port: 2222,
      user: "git",
      aliases: ["gitlab-corp"],
    });
    const singleRepoProfile = makeProfile({
      endpoints: [ep],
      scopes: [
        makeScope({
          endpointId: ep.id,
          kind: "single_repo",
          values: ["platform/core.git"],
          protocols: ["ssh", "scp"],
          autoRewriteUrl: true,
        }),
      ],
    });

    assert.equal(
      matchesEndpointInsteadOf("ssh://git@git.corp.internal:2222/platform/core.git", singleRepoProfile, ep),
      true,
    );
    assert.equal(
      matchesEndpointInsteadOf("git@git.corp.internal:platform/core.git", singleRepoProfile, ep),
      true,
    );
    assert.equal(
      matchesEndpointInsteadOf("ssh://git@git.corp.internal/platform/core.git", singleRepoProfile, ep),
      false,
    );
    assert.equal(
      matchesEndpointInsteadOf("git@git.corp.internal:platform/other.git", singleRepoProfile, ep),
      false,
    );

    const allHostProfile = makeProfile({
      endpoints: [ep],
      scopes: [
        makeScope({ endpointId: ep.id, kind: "all_host", values: [], autoRewriteUrl: true }),
        makeScope({ id: "sc-2", endpointId: ep.id, kind: "alias_only", values: [], autoRewriteUrl: true }),
      ],
    });
    assert.equal(
      matchesEndpointInsteadOf("git@git.corp.internal:platform/core.git", allHostProfile, ep),
      false,
    );
  });

  it("returns false when profile is disabled or endpoint lacks a distinct alias", () => {
    const epNoAlias = makeEndpoint({ hostname: "github.com", aliases: ["github.com"] });
    const profile = makeProfile({ endpoints: [epNoAlias] });
    assert.equal(matchesEndpointInsteadOf("git@github.com:acme/app.git", profile, epNoAlias), false);

    const epWithAlias = makeEndpoint({ hostname: "github.com", aliases: ["github-acme"] });
    const disabledProfile = makeProfile({ enabled: false, endpoints: [epWithAlias] });
    assert.equal(
      matchesEndpointInsteadOf("git@github.com:acme/app.git", disabledProfile, epWithAlias),
      false,
    );
  });
});

describe("isEndpointSynced", () => {
  it("detects exact match and any profile/endpoint drift", () => {
    const ep = makeEndpoint({ proxyJump: null, aliases: ["github-work", "gh-w"] });
    const committed = makeProfile({ endpoints: [ep] });

    assert.equal(isEndpointSynced([committed], structuredClone(committed), structuredClone(ep)), true);

    const aliasChanged = structuredClone(ep);
    aliasChanged.aliases = ["gh-w", "github-work"];
    assert.equal(isEndpointSynced([committed], committed, aliasChanged), false);

    const portChanged = structuredClone(ep);
    portChanged.port = 2222;
    assert.equal(isEndpointSynced([committed], committed, portChanged), false);

    const disabledProfile = structuredClone(committed);
    disabledProfile.enabled = false;
    assert.equal(isEndpointSynced([committed], disabledProfile, ep), false);

    // Null vs empty string on optional proxy fields should still be treated as equivalent
    const emptyProxyEp = structuredClone(ep);
    emptyProxyEp.proxyJump = "";
    assert.equal(isEndpointSynced([committed], committed, emptyProxyEp), true);
  });
});

describe("mergeDuplicateEndpoints", () => {
  it("merges identical endpoints, combines aliases/flags, remaps scopes, and drops redundant alias_only", () => {
    const ep1 = makeEndpoint({
      id: "ep-1",
      platform: "custom",
      hostname: "github.com",
      aliases: ["github-a", "github.com"],
      isDefaultHost: false,
      identitiesOnly: false,
    });
    const ep2 = makeEndpoint({
      id: "ep-2",
      platform: "github",
      hostname: "GITHUB.COM",
      aliases: ["github-b", "GITHUB-A"],
      isDefaultHost: true,
      identitiesOnly: true,
      useKeychain: true,
    });
    const epDistinctPort = makeEndpoint({
      id: "ep-3",
      hostname: "github.com",
      port: 443,
      aliases: ["github-443"],
    });

    const profile = makeProfile({
      endpoints: [ep1, ep2, epDistinctPort],
      scopes: [
        makeScope({
          id: "sc-all",
          endpointId: "ep-2",
          kind: "all_host",
          values: [],
          protocols: ["ssh", "scp", "https"],
        }),
        makeScope({
          id: "sc-alias-dup",
          endpointId: "ep-1",
          kind: "alias_only",
          values: [],
          protocols: ["ssh", "scp"],
        }),
        makeScope({
          id: "sc-owner-1",
          endpointId: "ep-1",
          kind: "owner_group",
          values: ["acme"],
        }),
        makeScope({
          id: "sc-owner-2",
          endpointId: "ep-2",
          kind: "owner_group",
          values: ["acme"],
        }),
      ],
    });

    const { profile: merged, mergedCount } = mergeDuplicateEndpoints(profile);

    assert.equal(mergedCount, 1);
    assert.equal(merged.endpoints.length, 2);

    const primary = merged.endpoints[0];
    assert.equal(primary.id, "ep-1");
    assert.equal(primary.platform, "github");
    assert.equal(primary.isDefaultHost, true);
    assert.equal(primary.identitiesOnly, true);
    assert.equal(primary.useKeychain, true);
    assert.deepEqual(primary.aliases, ["github-a", "github-b"]);

    // ep-3 kept separate due to port 443
    assert.equal(merged.endpoints[1].id, "ep-3");
    assert.equal(merged.endpoints[1].port, 443);

    // Scopes remapped to ep-1, duplicate owner_group collapsed, redundant alias_only dropped
    assert.deepEqual(
      merged.scopes.map((s) => `${s.kind}:${s.endpointId}`),
      ["all_host:ep-1", "owner_group:ep-1"],
    );
  });
});

describe("diagnoseSshTestResult", () => {
  const mkRes = (overrides: Partial<SshTestResult>): SshTestResult => ({
    endpointId: "h1",
    profileId: "ssh_host",
    targetHost: "Dmit",
    success: false,
    authenticatedUser: null,
    exitCode: 255,
    latencyMs: 300,
    summary: "",
    rawOutput: "",
    testedAt: "2026-12-26T00:00:00Z",
    command: "ssh -T Dmit true",
    verbose: false,
    ...overrides,
  });

  it("returns null on successful or missing results", () => {
    assert.equal(diagnoseSshTestResult(null), null);
    assert.equal(diagnoseSshTestResult(mkRes({ success: true })), null);
  });

  it("detects changed host key, extracting fingerprint, offending host, and line number", () => {
    const diag = diagnoseSshTestResult(
      mkRes({
        rawOutput: [
          "@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@",
          "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @",
          "@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@",
          "The fingerprint for the ED25519 key sent by the remote host is",
          "SHA256:084nHDq5r8cFObys9rlCvEHwU+NZtivo4TVKkRRN78A.",
          "Offending ED25519 key in /Users/alice/.ssh/known_hosts:9",
          "Host key for [69.63.222.0]:2222 has changed and you have requested strict checking.",
          "Host key verification failed.",
        ].join("\n"),
      }),
    );
    assert.deepEqual(diag, {
      kind: "host_key_changed",
      fingerprint: "SHA256:084nHDq5r8cFObys9rlCvEHwU+NZtivo4TVKkRRN78A",
      offendingHost: "[69.63.222.0]:2222",
      offendingLine: 9,
    });
  });

  it("detects first-time unknown host key separately from changed host key", () => {
    const diag = diagnoseSshTestResult(
      mkRes({
        rawOutput:
          "No ED25519 host key is known for 69.63.222.0 and you have requested strict checking.\nHost key verification failed.",
      }),
    );
    assert.equal(diag?.kind, "host_key_unknown");
    assert.equal(diag?.offendingHost, "69.63.222.0");
  });

  it("prioritizes bad_permissions over permission_denied and classifies network failures", () => {
    const badPerm = diagnoseSshTestResult(
      mkRes({
        rawOutput:
          "Permissions 0644 for '/Users/alice/.ssh/id_ed25519' are too open.\nLoad key: bad permissions\nroot@1.2.3.4: Permission denied (publickey).",
      }),
    );
    assert.equal(badPerm?.kind, "bad_permissions");

    assert.equal(
      diagnoseSshTestResult(
        mkRes({ rawOutput: "root@69.63.222.0: Permission denied (publickey)." }),
      )?.kind,
      "permission_denied",
    );
    assert.equal(
      diagnoseSshTestResult(
        mkRes({ rawOutput: "ssh: connect to host 69.63.222.0 port 22: Connection refused" }),
      )?.kind,
      "connection_refused",
    );
    assert.equal(
      diagnoseSshTestResult(
        mkRes({ rawOutput: "ssh: connect to host 69.63.222.0 port 22: Operation timed out" }),
      )?.kind,
      "timed_out",
    );
    assert.equal(
      diagnoseSshTestResult(
        mkRes({ rawOutput: "ssh: Could not resolve hostname bad.local: nodename nor servname" }),
      )?.kind,
      "dns_failed",
    );
  });
});
