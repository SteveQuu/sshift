import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  STAGED_DRAFT_STORAGE_KEY,
  applyKeyPurposeUpdate,
  clearPersistedDraft,
  collectValidTestKeys,
  countDraftChanges,
  loadPersistedDraft,
  mergeLastTests,
  normalizeConfig,
  savePersistedDraft,
  type KeyValueStorage,
} from "@/stores/appStore";
import type { ManagedConfig, Profile, SshHost, SshTestResult } from "@/types/models";

function makeMemoryStorage(): KeyValueStorage & { dump: () => Map<string, string> } {
  const map = new Map<string, string>();
  return {
    getItem: (key) => map.get(key) ?? null,
    setItem: (key, value) => {
      map.set(key, value);
    },
    removeItem: (key) => {
      map.delete(key);
    },
    dump: () => map,
  };
}

function makeProfile(id: string, epId = `ep-${id}`): Profile {
  return {
    id,
    name: `Profile ${id}`,
    color: "#3b82f6",
    gitUserName: `User ${id}`,
    gitUserEmail: `${id}@example.com`,
    routeStrategy: "ssh_alias",
    enabled: true,
    endpoints: [
      {
        id: epId,
        keyId: `key_${id}`,
        keyPath: `~/.ssh/key_${id}`,
        platform: "github",
        hostname: "github.com",
        port: 22,
        user: "git",
        aliases: [`gh-${id}`],
        isDefaultHost: false,
        identitiesOnly: true,
        useKeychain: false,
        addKeysToAgent: false,
        proxyJump: null,
        proxyCommand: null,
        customKeySettingsUrl: null,
      },
    ],
    scopes: [],
    notes: null,
  };
}

function makeHost(id: string): SshHost {
  return {
    id,
    name: `Host ${id}`,
    alias: `vps-${id}`,
    hostname: "10.0.0.10",
    port: 22,
    user: "root",
    keyId: "id_vps",
    keyPath: "~/.ssh/id_vps",
    identitiesOnly: true,
    useKeychain: false,
    addKeysToAgent: false,
    serverAliveInterval: 60,
    proxyJump: null,
    proxyCommand: null,
    notes: null,
    enabled: true,
  };
}

function makeConfig(overrides: Partial<ManagedConfig> = {}): ManagedConfig {
  return {
    protectionMode: "strict",
    defaultProfileId: null,
    profiles: [makeProfile("personal")],
    customRules: [],
    managedProfileIds: ["personal"],
    disabledRuleConditions: [],
    ruleOrder: [],
    sshHosts: [makeHost("prod")],
    keyPurposes: { key_personal: "git", id_vps: "ssh_host" },
    ...overrides,
  };
}

function makeTestResult(
  endpointId: string,
  testedAt: string,
  success = true,
): SshTestResult {
  return {
    endpointId,
    profileId: "personal",
    targetHost: "github.com",
    success,
    authenticatedUser: success ? "alice" : null,
    exitCode: success ? 1 : 255,
    latencyMs: 120,
    summary: success ? "ok" : "failed",
    rawOutput: "",
    testedAt,
  };
}

describe("countDraftChanges", () => {
  it("returns 0 for identical configs and case/order-equivalent keyPurposes", () => {
    const committed = makeConfig({
      keyPurposes: { Key_A: "git", id_vps: "ssh_host" },
    });
    const draft = makeConfig({
      keyPurposes: { id_vps: "ssh_host", key_a: "git" },
    });
    assert.equal(countDraftChanges(committed, draft), 0);
  });

  it("counts profile, customRule, sshHost, keyPurpose, and top-level policy changes accurately", () => {
    const committed = makeConfig();
    const draft = structuredClone(committed);

    draft.protectionMode = "default_fallback"; // +1
    draft.defaultProfileId = "personal"; // +1
    draft.profiles[0].gitUserEmail = "new@example.com"; // +1 (modified profile)
    draft.profiles.push(makeProfile("work")); // +1 (added profile)
    draft.customRules.push({
      id: "cr-1",
      profileId: "personal",
      kind: "gitdir",
      pattern: "~/code/",
      enabled: true,
    }); // +1
    draft.sshHosts.push(makeHost("staging")); // +1 (added host)
    draft.sshHosts[0].port = 2222; // +1 (modified host)
    draft.keyPurposes = { ...draft.keyPurposes, id_new: "ssh_host" }; // +1

    assert.equal(countDraftChanges(committed, draft), 8);

    // Removing an existing profile and sshHost also increments count
    const removedDraft = structuredClone(committed);
    removedDraft.profiles = [];
    removedDraft.sshHosts = [];
    assert.equal(countDraftChanges(committed, removedDraft), 2);
  });
});

describe("normalizeConfig & applyKeyPurposeUpdate", () => {
  it("fills missing optional collections without mutating input", () => {
    const raw = {
      protectionMode: "strict",
      defaultProfileId: null,
      profiles: [],
      customRules: [],
      managedProfileIds: [],
      disabledRuleConditions: [],
      ruleOrder: [],
    } as unknown as ManagedConfig;

    const normalized = normalizeConfig(raw);
    assert.deepEqual(normalized.sshHosts, []);
    assert.deepEqual(normalized.keyPurposes, {});
    assert.equal("sshHosts" in raw, false);
  });

  it("sets, replaces case-insensitively, and clears key purposes", () => {
    const afterSet = applyKeyPurposeUpdate({ ID_WORK: "git" }, "id_work", "ssh_host");
    assert.deepEqual(afterSet, { id_work: "ssh_host" });

    const afterClear = applyKeyPurposeUpdate(afterSet, "ID_WORK", null);
    assert.deepEqual(afterClear, {});
  });
});

describe("mergeLastTests & collectValidTestKeys", () => {
  it("preserves newer in-flight results, drops stale pre-bootstrap entries, and prunes deleted keys", () => {
    const committed = makeConfig({
      profiles: [makeProfile("p1", "ep-1")],
      sshHosts: [makeHost("h1")],
    });
    const draft = makeConfig({
      profiles: [makeProfile("p1", "ep-1"), makeProfile("p2", "ep-2")],
      sshHosts: [makeHost("h1")],
    });
    const validIds = collectValidTestKeys(committed, draft);
    assert.deepEqual([...validIds].sort(), ["ep-1", "ep-2", "ssh_host:h1"]);

    const bootstrapStartedAt = Date.parse("2026-06-01T10:00:00.000Z");

    const incoming: Record<string, SshTestResult> = {
      "ep-1": makeTestResult("ep-1", "2026-06-01T10:00:02.000Z", false),
    };
    const existing: Record<string, SshTestResult> = {
      // Newer than incoming & after bootstrapStartedAt -> should win
      "ep-1": makeTestResult("ep-1", "2026-06-01T10:00:05.000Z", true),
      // Only in existing & after bootstrapStartedAt -> should be kept
      "ep-2": makeTestResult("ep-2", "2026-06-01T10:00:01.000Z", true),
      // Valid host key, but older than bootstrapStartedAt -> should be dropped
      "ssh_host:h1": makeTestResult("h1", "2026-06-01T09:59:50.000Z", true),
      // Deleted endpoint (not in validIds) even though timestamp is fresh -> must be pruned
      "ep-deleted": makeTestResult("ep-deleted", "2026-06-01T10:00:10.000Z", true),
    };

    const merged = mergeLastTests(incoming, existing, bootstrapStartedAt, validIds);
    assert.equal(merged["ep-1"]?.success, true);
    assert.equal(merged["ep-1"]?.testedAt, "2026-06-01T10:00:05.000Z");
    assert.equal(merged["ep-2"]?.testedAt, "2026-06-01T10:00:01.000Z");
    assert.equal(merged["ssh_host:h1"], undefined);
    assert.equal(merged["ep-deleted"], undefined);
  });

  it("keeps incoming result when incoming timestamp is newer than existing", () => {
    const bootstrapStartedAt = Date.parse("2026-06-01T10:00:00.000Z");
    const validIds = new Set(["ep-1"]);
    const merged = mergeLastTests(
      { "ep-1": makeTestResult("ep-1", "2026-06-01T10:00:10.000Z", true) },
      { "ep-1": makeTestResult("ep-1", "2026-06-01T10:00:03.000Z", false) },
      bootstrapStartedAt,
      validIds,
    );
    assert.equal(merged["ep-1"]?.success, true);
    assert.equal(merged["ep-1"]?.testedAt, "2026-06-01T10:00:10.000Z");
  });
});

describe("persisted draft storage", () => {
  it("round-trips staged drafts and clears storage when changes drop to 0", () => {
    const storage = makeMemoryStorage();
    const committed = makeConfig();
    const draft = structuredClone(committed);
    draft.profiles[0].name = "Personal (Edited)";

    savePersistedDraft(committed, draft, storage);
    assert.ok(storage.getItem(STAGED_DRAFT_STORAGE_KEY));

    const restored = loadPersistedDraft(committed, storage);
    assert.ok(restored);
    assert.equal(restored.profiles[0].name, "Personal (Edited)");

    // Saving an identical draft removes storage entry
    savePersistedDraft(committed, structuredClone(committed), storage);
    assert.equal(storage.getItem(STAGED_DRAFT_STORAGE_KEY), null);
    assert.equal(loadPersistedDraft(committed, storage), null);
  });

  it("invalidates and removes persisted draft when committed config diverges or JSON is corrupt", () => {
    const storage = makeMemoryStorage();
    const committed = makeConfig();
    const draft = structuredClone(committed);
    draft.profiles[0].name = "Staged Change";

    savePersistedDraft(committed, draft, storage);

    // Committed config changed on disk -> fingerprint mismatch must invalidate & clear storage
    const updatedCommitted = structuredClone(committed);
    updatedCommitted.protectionMode = "read_only";
    assert.equal(loadPersistedDraft(updatedCommitted, storage), null);
    assert.equal(storage.getItem(STAGED_DRAFT_STORAGE_KEY), null);

    // Corrupt JSON must be cleared safely
    storage.setItem(STAGED_DRAFT_STORAGE_KEY, "{not-valid-json");
    assert.equal(loadPersistedDraft(committed, storage), null);
    assert.equal(storage.getItem(STAGED_DRAFT_STORAGE_KEY), null);

    // Malformed shape (profiles missing) must be cleared safely
    storage.setItem(
      STAGED_DRAFT_STORAGE_KEY,
      JSON.stringify({ baseFingerprint: "any", draftConfig: { profiles: "bad" } }),
    );
    assert.equal(loadPersistedDraft(committed, storage), null);
    assert.equal(storage.getItem(STAGED_DRAFT_STORAGE_KEY), null);

    // Explicit clear removes saved item
    savePersistedDraft(committed, draft, storage);
    clearPersistedDraft(storage);
    assert.equal(storage.getItem(STAGED_DRAFT_STORAGE_KEY), null);
  });
});
