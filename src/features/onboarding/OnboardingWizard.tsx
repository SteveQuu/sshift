import { useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  Check,
  CheckCircle2,
  Copy,
  ExternalLink,
  KeyRound,
  Lock,
  Server,
  ShieldCheck,
  Sparkles,
} from "lucide-react";
import { PlatformBadge, PlatformIcon } from "@/components/PlatformIcon";
import { Badge, Button, Input, Label, Modal, SegmentedControl, Select } from "@/components/ui";
import { api } from "@/lib/ipc";
import {
  PLATFORM_PRESETS,
  PROFILE_COLORS,
  cn,
  copyToClipboard,
  deduplicateKeyFilename,
  matchSshKeyMeta,
  normalizeGitdirPath,
  openExternalUrl,
  parseBackendError,
  slugifyId,
  uid,
  validateKeyFilename,
} from "@/lib/utils";
import { useAppStore, useI18n } from "@/stores/appStore";
import type {
  ManagedConfig,
  PlatformKind,
  Profile,
  ProtectionMode,
  StripInstructions,
} from "@/types/models";

export function OnboardingWizard() {
  const { zh, t } = useI18n();
  const open = useAppStore((s) => s.showWizard);
  const setShowWizard = useAppStore((s) => s.setShowWizard);
  const discovery = useAppStore((s) => s.discovery);
  const keys = useAppStore((s) => s.keys);
  const health = useAppStore((s) => s.health);
  const committed = useAppStore((s) => s.committedConfig);
  const draft = useAppStore((s) => s.draftConfig);
  const settings = useAppStore((s) => s.settings);
  const openDiffPreview = useAppStore((s) => s.openDiffPreview);
  const enterReadOnly = useAppStore((s) => s.enterReadOnly);
  const saveSettings = useAppStore((s) => s.saveSettings);
  const refreshKeys = useAppStore((s) => s.refreshKeys);
  const addToast = useAppStore((s) => s.addToast);

  const scenario = discovery?.scenario ?? "blank";
  const isMac = health?.os === "macos";

  // Scenario A (3-step wizard) state
  const [step, setStep] = useState(0);
  const [name, setName] = useState("Personal GitHub");
  const [gitName, setGitName] = useState("");
  const [gitEmail, setGitEmail] = useState("");
  const [platform, setPlatform] = useState<PlatformKind>("github");
  const [hostname, setHostname] = useState("github.com");
  const [portDraft, setPortDraft] = useState("22");
  const [ownerOrOrg, setOwnerOrOrg] = useState("");
  const [selectedKeyId, setSelectedKeyId] = useState("");
  const [selectedKeyPath, setSelectedKeyPath] = useState("");
  const [newKeyFilename, setNewKeyFilename] = useState("id_ed25519_personal_github");
  const [newKeyTouched, setNewKeyTouched] = useState(false);
  const [generatedPub, setGeneratedPub] = useState<string | null>(null);
  const [generatingKey, setGeneratingKey] = useState(false);

  const existingKeyNames = useMemo(() => keys.map((k) => k.filename), [keys]);
  const existingKeyNameSet = useMemo(
    () => new Set(existingKeyNames.map((n) => n.trim().toLowerCase())),
    [existingKeyNames],
  );
  const suggestedWizardKey = useMemo(() => {
    const cleanedName = name
      .trim()
      .toLowerCase()
      .replace(/[^a-z0-9_-]+/g, "_")
      .replace(/_+/g, "_")
      .replace(/^_|_$/g, "");
    const slug = cleanedName || platform || "personal";
    return deduplicateKeyFilename(`id_ed25519_${slug}`, existingKeyNames);
  }, [name, platform, existingKeyNames]);

  // Scenario B (single global) state
  const [bMode, setBMode] = useState<ProtectionMode>("default_fallback");

  // Scenario C (complex existing) 3-state selection: id -> "import" | "keep"
  const [hostDecisions, setHostDecisions] = useState<Record<string, "import" | "keep">>({});
  const [incDecisions, setIncDecisions] = useState<Record<string, "import" | "keep">>({});
  const [cMode, setCMode] = useState<ProtectionMode>("strict");
  const initializedForOpenRef = useRef(false);
  const userTouchedGitNameRef = useRef(false);
  const userTouchedGitEmailRef = useRef(false);
  const userTouchedKeyRef = useRef(false);

  const privateKeys = useMemo(() => keys.filter((k) => k.hasPrivateKey), [keys]);

  const externalGitHosts = useMemo(
    () =>
      (discovery?.sshHosts ?? []).filter(
        (h) => !h.inManagedBlock && h.category === "git_host",
      ),
    [discovery],
  );
  const externalNonGitHosts = useMemo(
    () =>
      (discovery?.sshHosts ?? []).filter(
        (h) => !h.inManagedBlock && h.category === "non_git_host",
      ),
    [discovery],
  );
  const externalIncludeIfs = useMemo(
    () => (discovery?.includeIfs ?? []).filter((i) => !i.inManagedBlock),
    [discovery],
  );

  useEffect(() => {
    if (!open) {
      initializedForOpenRef.current = false;
      userTouchedGitNameRef.current = false;
      userTouchedGitEmailRef.current = false;
      userTouchedKeyRef.current = false;
      return;
    }
    if (!discovery) return;

    if (!initializedForOpenRef.current) {
      initializedForOpenRef.current = true;
      setStep(0);
      setName(zh ? "个人 GitHub" : "Personal GitHub");
      setPlatform("github");
      setHostname("github.com");
      setPortDraft("22");
      setOwnerOrOrg("");
      setGeneratedPub(null);
      setNewKeyTouched(false);
      setGitName(discovery.globalUser?.name ?? "");
      setGitEmail(discovery.globalUser?.email ?? "");
      if (discovery.scenario === "blank" && privateKeys[0]) {
        setSelectedKeyId(privateKeys[0].id);
        setSelectedKeyPath(privateKeys[0].displayPath);
      } else {
        setSelectedKeyId("");
        setSelectedKeyPath("");
      }

      const hDec: Record<string, "import" | "keep"> = {};
      for (const h of externalGitHosts) {
        hDec[h.id] = "import";
      }
      setHostDecisions(hDec);

      const iDec: Record<string, "import" | "keep"> = {};
      for (const inc of externalIncludeIfs) {
        iDec[inc.id] = "import";
      }
      setIncDecisions(iDec);
      return;
    }

    // Fresh discovery arrived while wizard is open: sync untouched fields & new items cleanly
    if (!userTouchedGitNameRef.current) {
      setGitName(discovery.globalUser?.name ?? "");
    }
    if (!userTouchedGitEmailRef.current) {
      setGitEmail(discovery.globalUser?.email ?? "");
    }
    if (!userTouchedKeyRef.current && discovery.scenario === "blank" && !selectedKeyId && privateKeys[0]) {
      setSelectedKeyId(privateKeys[0].id);
      setSelectedKeyPath(privateKeys[0].displayPath);
    }

    setHostDecisions((prev) => {
      const next: Record<string, "import" | "keep"> = {};
      for (const h of externalGitHosts) {
        next[h.id] = prev[h.id] ?? "import";
      }
      return next;
    });
    setIncDecisions((prev) => {
      const next: Record<string, "import" | "keep"> = {};
      for (const inc of externalIncludeIfs) {
        next[inc.id] = prev[inc.id] ?? "import";
      }
      return next;
    });
  }, [open, discovery, privateKeys, externalGitHosts, externalIncludeIfs]);

  useEffect(() => {
    if (!open || newKeyTouched) return;
    setNewKeyFilename(suggestedWizardKey);
  }, [open, newKeyTouched, suggestedWizardKey]);

  const trimmedWizardKey = newKeyFilename.trim();
  const wizardKeyFormatError = validateKeyFilename(newKeyFilename);
  const wizardKeyDuplicate =
    Boolean(trimmedWizardKey) &&
    !wizardKeyFormatError &&
    existingKeyNameSet.has(trimmedWizardKey.toLowerCase());
  const nextWizardKey = wizardKeyDuplicate
    ? deduplicateKeyFilename(trimmedWizardKey, existingKeyNames)
    : null;

  const isValidEmail = (v?: string | null) => Boolean(v?.trim().includes("@"));

  const scenarioCNeedsFallbackIdentity = useMemo(() => {
    if (scenario !== "complex_existing") return false;
    const selectedHosts = externalGitHosts.filter((h) => hostDecisions[h.id] === "import");
    const selectedIncs = externalIncludeIfs.filter((i) => incDecisions[i.id] === "import");
    const fallbackComplete = Boolean(
      (discovery?.globalUser?.name ?? "").trim() &&
        isValidEmail(discovery?.globalUser?.email),
    );
    if (fallbackComplete) return false;
    if (selectedIncs.some((inc) => !inc.resolvedName?.trim() || !isValidEmail(inc.resolvedEmail))) {
      return true;
    }
    if (selectedHosts.length === 0) return false;
    const matchedIncHosts = new Set<string>();
    for (const inc of selectedIncs) {
      if (inc.condition.startsWith("hasconfig:remote.*.url:")) {
        const pat = inc.condition.slice("hasconfig:remote.*.url:".length).trim();
        const m = pat.match(/^(?:https?:\/\/|ssh:\/\/)?(?:[^@/\s]+@)?([^:/\s]+)/i);
        if (m?.[1] && inc.resolvedName?.trim() && isValidEmail(inc.resolvedEmail)) {
          matchedIncHosts.add(m[1].toLowerCase());
        }
      }
    }
    for (const r of draft.customRules) {
      if (r.kind !== "remote_url") continue;
      const prof = draft.profiles.find((p) => p.id === r.profileId);
      if (!prof?.gitUserName.trim() || !isValidEmail(prof.gitUserEmail)) continue;
      const m = r.pattern.trim().match(/^(?:https?:\/\/|ssh:\/\/)?(?:[^@/\s]+@)?([^:/\s]+)/i);
      if (m?.[1]) matchedIncHosts.add(m[1].toLowerCase());
    }
    return selectedHosts.some((h) => {
      const hn = h.hostname || h.patterns[0] || "";
      return ![hn, ...h.patterns].some((tok) => tok && matchedIncHosts.has(tok.toLowerCase()));
    });
  }, [
    scenario,
    externalGitHosts,
    externalIncludeIfs,
    hostDecisions,
    incDecisions,
    discovery,
    draft.customRules,
    draft.profiles,
  ]);

  if (!open || !discovery) return null;

  const generateWizardKey = async () => {
    setGeneratingKey(true);
    try {
      const created = await api.generateKey({
        filename: newKeyFilename.trim() || "id_ed25519_personal",
        algorithm: "ed25519",
        bits: null,
        comment: gitEmail.trim(),
        passphrase: "",
        addToAgent: false,
        useAppleKeychain: false,
      });
      await refreshKeys();
      setSelectedKeyId(created.id);
      setSelectedKeyPath(created.displayPath);
      setGeneratedPub(created.publicKeyText);
      setNewKeyTouched(false);
      addToast("success", zh ? `已生成密钥 ~/.ssh/${created.filename}` : `Generated ~/.ssh/${created.filename}`);
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    } finally {
      setGeneratingKey(false);
    }
  };

  const finishScenarioAorB = async (mode: ProtectionMode, stripGlobal: boolean) => {
    const basePid = slugifyId(name || platform || "default");
    const existingIds = new Set(draft.profiles.map((p) => p.id.toLowerCase()));
    let pid = basePid;
    let suffix = 2;
    while (existingIds.has(pid.toLowerCase())) {
      pid = `${basePid}-${suffix++}`;
    }
    const parsedPort = portDraft.trim() === "" ? 22 : Math.floor(Number(portDraft));
    const clampedPort = Number.isFinite(parsedPort)
      ? Math.min(65535, Math.max(1, parsedPort))
      : 22;
    const epId = uid("ep");
    const owners = ownerOrOrg
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);
    const profile: Profile = {
      id: pid,
      name: name.trim() || (zh ? "默认账号" : "Default Profile"),
      color: PROFILE_COLORS[draft.profiles.length % PROFILE_COLORS.length],
      gitUserName: gitName.trim(),
      gitUserEmail: gitEmail.trim(),
      routeStrategy: "ssh_alias",
      enabled: true,
      endpoints: [
        {
          id: epId,
          keyId: selectedKeyId,
          keyPath: selectedKeyPath,
          platform,
          hostname: hostname.trim() || "github.com",
          port: clampedPort,
          user: "git",
          aliases: [],
          isDefaultHost: true,
          identitiesOnly: true,
          useKeychain: isMac,
          addKeysToAgent: true,
          proxyJump: null,
          proxyCommand: null,
          customKeySettingsUrl: null,
        },
      ],
      scopes: [
        {
          id: uid("sc"),
          endpointId: epId,
          kind: owners.length > 0 ? "owner_group" : "all_host",
          values: owners,
          protocols: ["ssh", "scp", "https"],
          caseInsensitiveVariants: owners.length > 0,
          autoRewriteUrl: false,
          enabled: true,
        },
      ],
      notes: null,
    };

    const nextConfig: ManagedConfig = {
      ...structuredClone(draft),
      protectionMode: mode,
      defaultProfileId: mode === "default_fallback" ? pid : null,
      profiles: [...structuredClone(draft.profiles), profile],
    };

    const strip: StripInstructions | null = stripGlobal
      ? { sshConfigRanges: [], gitconfigRanges: [], stripExternalGlobalUser: true }
      : null;

    await openDiffPreview({
      config: nextConfig,
      reason:
        scenario === "blank"
          ? zh
            ? "首次引导：初始化首个账号档案"
            : "Onboarding: initialize first profile"
          : zh
            ? "首次引导：迁移传统单账号全局配置"
            : "Onboarding: migrate global Git identity",
      forced: true,
      strip,
      completeOnboarding: true,
    });
  };

  const finishScenarioC = async () => {
    const selectedHosts = externalGitHosts.filter((h) => hostDecisions[h.id] === "import");
    const selectedIncs = externalIncludeIfs.filter((i) => incDecisions[i.id] === "import");

    if (selectedHosts.length === 0 && selectedIncs.length === 0) {
      const ok = await saveSettings({ onboardingCompleted: true });
      if (ok) setShowWizard(false);
      return;
    }

    const next = structuredClone(draft);
    next.protectionMode = cMode;
    const strip: StripInstructions = {
      sshConfigRanges: selectedHosts.map((h) => h.lineRange),
      gitconfigRanges: selectedIncs.map((i) => i.lineRange),
      stripExternalGlobalUser: cMode === "strict",
    };

    const profileMap = new Map<string, Profile>();
    const takenIdsLower = new Set<string>();
    const existingProfileIds = new Set<string>();
    for (const p of next.profiles) {
      profileMap.set(p.id, p);
      takenIdsLower.add(p.id.toLowerCase());
      existingProfileIds.add(p.id);
    }
    const allocateUniquePid = (raw: string) => {
      const base = slugifyId(raw);
      let candidate = base;
      let idx = 2;
      while (takenIdsLower.has(candidate.toLowerCase())) {
        candidate = `${base}-${idx++}`;
      }
      takenIdsLower.add(candidate.toLowerCase());
      return candidate;
    };
    const fallbackName = gitName.trim();
    const fallbackEmail = gitEmail.trim();
    let colorIdx = next.profiles.length;

    // 1. Group selected includeIf rules by normalized full target identity file path (prevents merging ~/work/.gitconfig and ~/personal/.gitconfig)
    const pathToPid = new Map<string, string>();
    for (const inc of selectedIncs) {
      const normIncPath = inc.path.trim().replace(/\\/g, "/").toLowerCase();
      let pid = pathToPid.get(normIncPath);
      const parts = inc.path.split(/[\\/]/).filter(Boolean);
      const fileStem = parts[parts.length - 1] || "imported";
      const parentDir = parts.length >= 2 ? parts[parts.length - 2] : "";
      const strippedStem = fileStem.replace(/^\.gitconfig[-_.]?/, "");
      const labelSource = strippedStem || (parentDir && parentDir !== "~" ? parentDir : fileStem);
      if (!pid) {
        pid = allocateUniquePid(labelSource);
        pathToPid.set(normIncPath, pid);
      }
      let prof = profileMap.get(pid);
      if (!prof) {
        const resolvedUserName = inc.resolvedName?.trim() || fallbackName;
        const resolvedUserEmail = isValidEmail(inc.resolvedEmail)
          ? inc.resolvedEmail!.trim()
          : fallbackEmail;
        const identityValid = Boolean(resolvedUserName && isValidEmail(resolvedUserEmail));
        prof = {
          id: pid,
          name: labelSource || pid,
          color: PROFILE_COLORS[colorIdx++ % PROFILE_COLORS.length],
          gitUserName: resolvedUserName,
          gitUserEmail: resolvedUserEmail,
          routeStrategy: inc.resolvedSshCommand ? "ssh_command" : "ssh_alias",
          enabled: identityValid,
          endpoints: [],
          scopes: [],
          notes: null,
        };
        profileMap.set(pid, prof);
      }

      if (inc.condition.startsWith("gitdir")) {
        const rawDir = inc.condition.replace(/^gitdir(\/i)?:/, "");
        const dir = normalizeGitdirPath(rawDir);
        if (dir) {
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
          if (!gitdirScope.values.some((v) => v.toLowerCase() === dir.toLowerCase())) {
            gitdirScope.values.push(dir);
          }
        }
      } else if (inc.condition.startsWith("hasconfig:remote.*.url:")) {
        const pat = inc.condition.slice("hasconfig:remote.*.url:".length).trim();
        const exists = next.customRules.some(
          (r) =>
            r.profileId === pid &&
            r.kind === "remote_url" &&
            r.pattern.trim().toLowerCase() === pat.toLowerCase(),
        );
        if (pat && !exists) {
          next.customRules.push({
            id: uid("cr"),
            profileId: pid,
            kind: "remote_url",
            pattern: pat,
            enabled: true,
          });
        }
      }
    }

    const mergeOrPushEndpoint = (prof: Profile, ep: Profile["endpoints"][number]) => {
      const existing = prof.endpoints.find(
        (cur) =>
          cur.hostname.trim().toLowerCase() === ep.hostname.trim().toLowerCase() &&
          cur.port === ep.port &&
          cur.user.trim() === ep.user.trim() &&
          cur.keyPath.trim() === ep.keyPath.trim() &&
          (cur.proxyJump ?? "").trim() === (ep.proxyJump ?? "").trim() &&
          (cur.proxyCommand ?? "").trim() === (ep.proxyCommand ?? "").trim(),
      );
      if (existing) {
        existing.isDefaultHost = existing.isDefaultHost || ep.isDefaultHost;
        const seen = new Set(existing.aliases.map((a) => a.trim().toLowerCase()));
        for (const a of ep.aliases) {
          const clean = a.trim();
          if (clean && !seen.has(clean.toLowerCase())) {
            seen.add(clean.toLowerCase());
            existing.aliases.push(clean);
          }
        }
        return existing.id;
      }
      prof.endpoints.push(ep);
      return ep.id;
    };

    // 2. Convert selected SSH Git hosts into endpoints (matching profile by host hint when possible)
    for (const h of selectedHosts) {
      const hn = h.hostname || h.patterns[0] || "";
      const isDefault = h.patterns.some((p) => p.toLowerCase() === hn.toLowerCase());
      const aliases = h.patterns.filter((p) => p.toLowerCase() !== hn.toLowerCase());
      const keyPath = h.identityFiles[0] || "";
      const matchedKey = keyPath
        ? matchSshKeyMeta(keys, "", keyPath, {
            os: health?.os,
            homeDir: health?.homeDir,
          })
        : undefined;
      const keyId = matchedKey?.id ?? "";

      const epId = uid("ep");
      const endpoint = {
        id: epId,
        keyId,
        keyPath,
        platform: h.platformGuess,
        hostname: hn,
        port: h.port || 22,
        user: h.user || "git",
        aliases,
        isDefaultHost: isDefault,
        identitiesOnly: true,
        useKeychain: h.useKeychain,
        addKeysToAgent: h.addKeysToAgent,
        proxyJump: h.proxyJump,
        proxyCommand: h.proxyCommand,
        customKeySettingsUrl: null,
      };

      // Match host/alias strictly against the host segment of remote URL rules (avoid substring hits like "git").
      const tokens = new Set([hn, ...aliases].map((s) => s.toLowerCase()).filter(Boolean));
      const matchedRule = next.customRules.find((r) => {
        if (r.kind !== "remote_url") return false;
        const m = r.pattern.trim().match(/^(?:https?:\/\/|ssh:\/\/)?(?:[^@/\s]+@)?([^:/\s]+)/i);
        const ruleHost = m?.[1]?.toLowerCase();
        return Boolean(ruleHost && tokens.has(ruleHost));
      });
      if (matchedRule && profileMap.has(matchedRule.profileId)) {
        mergeOrPushEndpoint(profileMap.get(matchedRule.profileId)!, endpoint);
        continue;
      }

      const pid = allocateUniquePid(aliases[0] || hn || "git");
      const hostIdentityValid = Boolean(fallbackName.trim() && isValidEmail(fallbackEmail));
      const prof: Profile = {
        id: pid,
        name: aliases[0] || hn || pid,
        color: PROFILE_COLORS[colorIdx++ % PROFILE_COLORS.length],
        gitUserName: fallbackName,
        gitUserEmail: fallbackEmail,
        routeStrategy: "ssh_alias",
        enabled: hostIdentityValid,
        endpoints: [],
        scopes: [
          {
            id: uid("sc"),
            endpointId: epId,
            kind: isDefault ? "all_host" : "alias_only",
            values: [],
            protocols: isDefault ? ["ssh", "scp", "https"] : ["ssh", "scp"],
            caseInsensitiveVariants: false,
            autoRewriteUrl: false,
            enabled: true,
          },
        ],
        notes: null,
      };
      profileMap.set(pid, prof);
      mergeOrPushEndpoint(prof, endpoint);
    }

    next.profiles = Array.from(profileMap.values());
    if (cMode === "default_fallback" && !next.defaultProfileId) {
      next.defaultProfileId =
        next.profiles.find((p) => p.enabled)?.id ?? next.profiles[0]?.id ?? null;
    }

    const importedMissingIdentity = next.profiles.some(
      (p) => !existingProfileIds.has(p.id) && (!p.gitUserName.trim() || !isValidEmail(p.gitUserEmail)),
    );
    if (importedMissingIdentity) {
      addToast(
        "warning",
        zh
          ? "部分导入账号缺少有效的 Git 姓名或邮箱，已先置为停用状态；可在「账号档案」补全后启用"
          : "Some imported profile(s) lack a valid Git name or email and were staged as disabled; complete and enable them in Profiles",
      );
    }

    await openDiffPreview({
      config: next,
      reason: zh
        ? `首次导入：托管 ${selectedHosts.length} 个 SSH 主机与 ${selectedIncs.length} 条 includeIf 规则`
        : `Import: adopt ${selectedHosts.length} SSH host(s) & ${selectedIncs.length} includeIf rule(s)`,
      forced: true,
      strip,
      completeOnboarding: true,
    });
  };

  const scenarioBanner = {
    blank: { title: t.wizard.scenarioA, desc: t.wizard.scenarioADesc, variant: "info" as const },
    single_global: {
      title: t.wizard.scenarioB,
      desc: t.wizard.scenarioBDesc,
      variant: "warning" as const,
    },
    complex_existing: {
      title: t.wizard.scenarioC,
      desc: t.wizard.scenarioCDesc,
      variant: "info" as const,
    },
    already_managed: {
      title: t.wizard.scenarioD,
      desc: t.wizard.scenarioDDesc,
      variant: "success" as const,
    },
  }[scenario];

  return (
    <Modal
      open={open}
      onClose={settings.onboardingCompleted ? () => setShowWizard(false) : undefined}
      title={t.wizard.title}
      subtitle={t.wizard.subtitle}
      badge={<Badge variant={scenarioBanner.variant}>{scenarioBanner.title}</Badge>}
      widthClass="max-w-3xl"
      footer={
        <>
          <Button
            variant="ghost"
            size="sm"
            onClick={() => void enterReadOnly(true)}
            className="text-muted-foreground"
          >
            <Lock className="h-3.5 w-3.5" />
            {t.wizard.readOnlyExit}
          </Button>
          <div className="flex items-center gap-2">
            {settings.onboardingCompleted && (
              <Button variant="outline" size="sm" onClick={() => setShowWizard(false)}>
                {t.common.close}
              </Button>
            )}

            {scenario === "already_managed" && (
              <Button
                size="sm"
                onClick={async () => {
                  const ok = await saveSettings({ onboardingCompleted: true });
                  if (ok) setShowWizard(false);
                }}
              >
                {t.wizard.enterDirect}
              </Button>
            )}

            {scenario === "blank" && (
              <>
                {step > 0 && (
                  <Button variant="outline" size="sm" onClick={() => setStep(step - 1)}>
                    {t.common.back}
                  </Button>
                )}
                {step < 2 ? (
                  <Button
                    size="sm"
                    disabled={step === 0 && (!gitName.trim() || !gitEmail.includes("@"))}
                    title={
                      step === 0 && (!gitName.trim() || !gitEmail.includes("@"))
                        ? zh
                          ? "请先填写 Git 提交姓名与有效邮箱"
                          : "Enter a Git name and valid email first"
                        : undefined
                    }
                    onClick={() => setStep(step + 1)}
                  >
                    {t.common.next}
                  </Button>
                ) : (
                  <Button
                    size="sm"
                    disabled={!gitName.trim() || !gitEmail.includes("@") || !hostname.trim()}
                    title={
                      !gitName.trim() || !gitEmail.includes("@")
                        ? zh
                          ? "请先在第 1 步填写 Git 提交姓名与有效邮箱"
                          : "Complete Git name and email in Step 1"
                        : !hostname.trim()
                          ? zh
                            ? "请填写服务器地址"
                            : "Enter a hostname"
                          : undefined
                    }
                    onClick={() => void finishScenarioAorB("strict", false)}
                  >
                    {t.wizard.previewAndFinish}
                  </Button>
                )}
              </>
            )}

            {scenario === "single_global" && (
              <Button
                size="sm"
                disabled={!gitName.trim() || !gitEmail.includes("@") || !hostname.trim()}
                onClick={() => void finishScenarioAorB(bMode, true)}
              >
                {t.wizard.previewAndFinish}
              </Button>
            )}

            {scenario === "complex_existing" && (
              <Button size="sm" onClick={() => void finishScenarioC()}>
                {externalGitHosts.some((h) => hostDecisions[h.id] === "import") ||
                externalIncludeIfs.some((i) => incDecisions[i.id] === "import")
                  ? t.wizard.previewAndFinish
                  : t.wizard.noItemsSelected}
              </Button>
            )}
          </div>
        </>
      }
    >
      <div className="space-y-4">
        <div className="flex items-start gap-2.5 rounded-lg border border-border bg-muted/40 p-3 text-[12px]">
          <Sparkles className="mt-0.5 h-4 w-4 text-foreground/70 shrink-0" />
          <div className="space-y-1 min-w-0">
            <div className="font-medium text-foreground">{scenarioBanner.desc}</div>
            <div className="flex flex-wrap gap-3 font-mono text-[11px] text-muted-foreground">
              <span>{zh ? "SSH 密钥" : "SSH keys"}: {discovery.keyCount}</span>
              <span>{zh ? "Git 主机" : "Git hosts"}: {discovery.gitHostCount}</span>
              <span>{zh ? "非 Git 主机" : "Non-Git hosts"}: {discovery.nonGitHostCount}</span>
              <span>{zh ? "条件规则" : "Routing rules"}: {discovery.includeIfs.length}</span>
            </div>
          </div>
        </div>

        {/* Scenario A: 3-Step Clean Setup */}
        {scenario === "blank" && (
          <div className="space-y-4">
            {(() => {
              const step0Valid = Boolean(gitName.trim() && gitEmail.includes("@"));
              return (
                <div className="flex flex-wrap items-center gap-2">
                  {[t.wizard.stepIdentity, t.wizard.stepKey, t.wizard.stepPlatform].map((lbl, i) => {
                    const locked = i > 0 && !step0Valid;
                    return (
                      <button
                        key={lbl}
                        type="button"
                        disabled={locked}
                        title={
                          locked
                            ? zh
                              ? "请先在第 1 步填写 Git 姓名与有效邮箱"
                              : "Complete Git name and valid email in Step 1 first"
                            : undefined
                        }
                        onClick={() => setStep(i)}
                        className={cn(
                          "flex items-center gap-1.5 rounded-full border px-3 py-1 text-[11.5px] font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                          locked ? "opacity-45 cursor-not-allowed" : "cursor-pointer",
                          step === i
                            ? "border-primary bg-primary text-primary-foreground"
                            : step > i
                              ? "border-emerald-500/35 bg-emerald-500/[0.09] text-emerald-700 dark:text-emerald-300"
                              : "border-border text-muted-foreground",
                        )}
                      >
                        <span className="font-mono">{i + 1}</span>
                        {lbl}
                      </button>
                    );
                  })}
                </div>
              );
            })()}

            {step === 0 && (
              <div className="grid gap-3 sm:grid-cols-2">
                <div className="sm:col-span-2">
                  <Label>{t.profiles.displayName}</Label>
                  <Input
                    value={name}
                    placeholder={t.profiles.displayNamePh}
                    onChange={(e) => setName(e.target.value)}
                  />
                </div>
                <div>
                  <Label>{t.profiles.gitUserName}</Label>
                  <Input
                    value={gitName}
                    placeholder="Alice"
                    onChange={(e) => {
                      userTouchedGitNameRef.current = true;
                      setGitName(e.target.value);
                    }}
                  />
                </div>
                <div>
                  <Label>{t.profiles.gitUserEmail}</Label>
                  <Input
                    className="font-mono"
                    type="email"
                    value={gitEmail}
                    placeholder="alice@example.com"
                    onChange={(e) => {
                      userTouchedGitEmailRef.current = true;
                      setGitEmail(e.target.value);
                    }}
                  />
                </div>
                {(!gitName.trim() || !gitEmail.includes("@")) && (
                  <p className="sm:col-span-2 text-[11px] text-muted-foreground">
                    {zh
                      ? "请填写 Git 提交姓名和包含 @ 的有效邮箱以进入下一步。"
                      : "Enter your Git commit name and a valid email address to continue."}
                  </p>
                )}
              </div>
            )}

            {step === 1 && (
              <div className="space-y-3">
                {privateKeys.length > 0 && (
                  <div>
                    <Label>{t.wizard.useExistingKey}</Label>
                    <Select
                      className="font-mono"
                      value={selectedKeyId}
                      onChange={(e) => {
                        userTouchedKeyRef.current = true;
                        const found = privateKeys.find((k) => k.id === e.target.value);
                        if (found) {
                          setSelectedKeyId(found.id);
                          setSelectedKeyPath(found.displayPath);
                          setGeneratedPub(found.publicKeyText);
                        } else {
                          setSelectedKeyId("");
                          setSelectedKeyPath("");
                          setGeneratedPub(null);
                        }
                      }}
                    >
                      <option value="">{t.profiles.selectKey}</option>
                      {privateKeys.map((k) => (
                        <option key={k.id} value={k.id}>
                          {k.filename} ({k.algorithm.toUpperCase()})
                        </option>
                      ))}
                    </Select>
                  </div>
                )}

                <div className="rounded-lg border border-border bg-muted/25 p-3.5 space-y-2.5">
                  <div className="flex items-center gap-2 text-[12.5px] font-medium">
                    <KeyRound className="h-4 w-4 text-foreground/75" />
                    {t.wizard.generateKeyNow}
                  </div>
                  <div className="flex gap-2">
                    <Input
                      className={cn(
                        "font-mono",
                        (wizardKeyDuplicate || (newKeyTouched && wizardKeyFormatError)) &&
                          "border-destructive focus-visible:border-destructive",
                      )}
                      value={newKeyFilename}
                      onChange={(e) => {
                        setNewKeyTouched(true);
                        setNewKeyFilename(e.target.value);
                      }}
                    />
                    <Button
                      variant="secondary"
                      disabled={
                        generatingKey ||
                        Boolean(wizardKeyFormatError) ||
                        wizardKeyDuplicate ||
                        committed.protectionMode === "read_only"
                      }
                      title={
                        committed.protectionMode === "read_only"
                          ? zh
                            ? "当前处于只读模式，请先切换防串号模式再生成密钥"
                            : "Switch out of read-only mode to generate a key"
                          : undefined
                      }
                      onClick={() => void generateWizardKey()}
                    >
                      {generatingKey ? t.common.loading : t.common.create}
                    </Button>
                  </div>
                  {wizardKeyDuplicate ? (
                    <p className="text-[11px] text-destructive">
                      {zh
                        ? `~/.ssh/${trimmedWizardKey} 已存在，`
                        : `~/.ssh/${trimmedWizardKey} already exists. `}
                      {nextWizardKey && (
                        <button
                          type="button"
                          onClick={() => setNewKeyFilename(nextWizardKey)}
                          className="font-mono underline underline-offset-2 cursor-pointer"
                        >
                          {zh ? `改为 ${nextWizardKey}` : `Use ${nextWizardKey}`}
                        </button>
                      )}
                    </p>
                  ) : newKeyTouched && wizardKeyFormatError === "invalid" ? (
                    <p className="text-[11px] text-destructive">
                      {zh
                        ? "文件名不能包含空格、斜杠、..、开头 . 或 .pub 后缀"
                        : "Must not contain spaces, slashes, '..', leading '.', or '.pub'"}
                    </p>
                  ) : newKeyTouched && wizardKeyFormatError === "reserved" ? (
                    <p className="text-[11px] text-destructive">
                      {zh
                        ? `「${trimmedWizardKey}」为 OpenSSH 保留文件名`
                        : `"${trimmedWizardKey}" is a reserved OpenSSH filename`}
                    </p>
                  ) : null}
                  {generatedPub && (
                    <div className="space-y-1.5 pt-1">
                      <pre className="overflow-x-auto rounded border border-border bg-card p-2 font-mono text-[10.5px] text-muted-foreground">
                        {generatedPub}
                      </pre>
                      <Button
                        variant="outline"
                        size="xs"
                        onClick={async () => {
                          const ok = await copyToClipboard(generatedPub);
                          addToast(
                            ok ? "success" : "error",
                            ok
                              ? t.common.copied
                              : zh
                                ? "复制失败，请重试"
                                : "Failed to copy to clipboard",
                          );
                        }}
                      >
                        <Copy className="h-3 w-3" />
                        {t.keys.copyPub}
                      </Button>
                    </div>
                  )}
                </div>
              </div>
            )}

            {step === 2 && (
              <div className="space-y-3">
                <div className="flex flex-wrap gap-1.5">
                  {(Object.keys(PLATFORM_PRESETS) as PlatformKind[]).map((pk) => (
                    <button
                      key={pk}
                      type="button"
                      onClick={() => {
                        setPlatform(pk);
                        setHostname(PLATFORM_PRESETS[pk].hostname);
                        setPortDraft(String(PLATFORM_PRESETS[pk].port));
                      }}
                      className={cn(
                        "inline-flex items-center gap-1.5 rounded-[7px] border px-3 py-1.5 text-[12px] font-medium cursor-pointer transition-colors",
                        platform === pk
                          ? "border-primary bg-primary text-primary-foreground"
                          : "border-border bg-card text-muted-foreground hover:text-foreground",
                      )}
                    >
                      <PlatformIcon platform={pk} className="h-3.5 w-3.5" />
                      {PLATFORM_PRESETS[pk].label}
                    </button>
                  ))}
                </div>
                <div className="grid gap-3 sm:grid-cols-3">
                  <div className="sm:col-span-2">
                    <Label>{t.profiles.hostname}</Label>
                    <Input
                      className="font-mono"
                      value={hostname}
                      onChange={(e) => setHostname(e.target.value)}
                    />
                  </div>
                  <div>
                    <Label>{t.profiles.port}</Label>
                    <Input
                      className="font-mono"
                      type="number"
                      min={1}
                      max={65535}
                      value={portDraft}
                      onChange={(e) => setPortDraft(e.target.value)}
                      onBlur={() => {
                        const raw = portDraft.trim();
                        if (!raw) {
                          setPortDraft("22");
                          return;
                        }
                        const n = Math.floor(Number(raw));
                        setPortDraft(
                          Number.isFinite(n) ? String(Math.min(65535, Math.max(1, n))) : "22",
                        );
                      }}
                    />
                  </div>
                </div>
                <div>
                  <Label>
                    {t.profiles.kindOwnerGroup} ({t.common.optional} —{" "}
                    {zh ? "留空则整站匹配" : "leave empty for entire host"})
                  </Label>
                  <Input
                    className="font-mono"
                    value={ownerOrOrg}
                    placeholder="alice, my-org"
                    onChange={(e) => setOwnerOrOrg(e.target.value)}
                  />
                </div>
                {PLATFORM_PRESETS[platform].keySettingsUrl && (
                  <Button
                    variant="subtle"
                    size="xs"
                    onClick={async () => {
                      try {
                        await openExternalUrl(PLATFORM_PRESETS[platform].keySettingsUrl);
                      } catch (err) {
                        addToast("error", parseBackendError(err).message);
                      }
                    }}
                  >
                    <ExternalLink className="h-3 w-3" />
                    {t.keys.openPlatform} ({PLATFORM_PRESETS[platform].label})
                  </Button>
                )}
              </div>
            )}
          </div>
        )}

        {/* Scenario B: Classic Single Global Identity */}
        {scenario === "single_global" && (
          <div className="space-y-4">
            <div className="rounded-lg border border-border bg-card p-3.5 space-y-1">
              <div className="text-[11.5px] font-medium text-muted-foreground">
                {t.wizard.detectedGlobal}
              </div>
              <div className="font-mono text-[13px]">
                {discovery.globalUser?.name || "—"} &lt;{discovery.globalUser?.email || "—"}&gt;
              </div>
            </div>

            <div className="grid gap-2.5 sm:grid-cols-2">
              <button
                type="button"
                onClick={() => setBMode("strict")}
                className={cn(
                  "rounded-lg border p-3 text-left cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                  bMode === "strict"
                    ? "border-emerald-500/60 bg-emerald-500/8"
                    : "border-border hover:bg-accent/50",
                )}
              >
                <div className="text-[12.5px] font-semibold">{t.wizard.migrateStrict}</div>
                <p className="mt-1 text-[11px] text-muted-foreground">{t.protection.strictDesc}</p>
              </button>
              <button
                type="button"
                onClick={() => setBMode("default_fallback")}
                className={cn(
                  "rounded-lg border p-3 text-left cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                  bMode === "default_fallback"
                    ? "border-amber-500/60 bg-amber-500/8"
                    : "border-border hover:bg-accent/50",
                )}
              >
                <div className="text-[12.5px] font-semibold">{t.wizard.migrateFallback}</div>
                <p className="mt-1 text-[11px] text-muted-foreground">{t.protection.fallbackDesc}</p>
              </button>
            </div>

            <div className="grid gap-3 sm:grid-cols-2">
              <div>
                <Label>{t.profiles.displayName}</Label>
                <Input
                  value={name}
                  placeholder={t.profiles.displayNamePh}
                  onChange={(e) => setName(e.target.value)}
                />
              </div>
              <div>
                <Label>{t.profiles.hostname}</Label>
                <Input
                  className="font-mono"
                  value={hostname}
                  onChange={(e) => setHostname(e.target.value)}
                />
              </div>
              <div>
                <Label>{t.profiles.gitUserName}</Label>
                <Input
                  value={gitName}
                  onChange={(e) => {
                    userTouchedGitNameRef.current = true;
                    setGitName(e.target.value);
                  }}
                />
              </div>
              <div>
                <Label>{t.profiles.gitUserEmail}</Label>
                <Input
                  className="font-mono"
                  value={gitEmail}
                  onChange={(e) => {
                    userTouchedGitEmailRef.current = true;
                    setGitEmail(e.target.value);
                  }}
                />
              </div>
              {privateKeys.length > 0 && (
                <div className="sm:col-span-2">
                  <Label>
                    {t.profiles.sshKey} ({t.common.optional})
                  </Label>
                  <Select
                    className="font-mono"
                    value={selectedKeyId}
                    onChange={(e) => {
                      userTouchedKeyRef.current = true;
                      const found = privateKeys.find((k) => k.id === e.target.value);
                      if (found) {
                        setSelectedKeyId(found.id);
                        setSelectedKeyPath(found.displayPath);
                      } else {
                        setSelectedKeyId("");
                        setSelectedKeyPath("");
                      }
                    }}
                  >
                    <option value="">
                      {zh
                        ? "暂不绑定私钥（稍后在账号档案中选择）"
                        : "None (assign later in Profiles)"}
                    </option>
                    {privateKeys.map((k) => (
                      <option key={k.id} value={k.id}>
                        {k.filename} ({k.algorithm.toUpperCase()})
                      </option>
                    ))}
                  </Select>
                </div>
              )}
            </div>
          </div>
        )}

        {/* Scenario C: Complex Existing Config (3-state selection!) */}
        {scenario === "complex_existing" && (
          <div className="space-y-4">
            <div className="flex flex-wrap items-center gap-2.5">
              <span className="text-[12px] font-medium text-muted-foreground">
                {t.protection.label}:
              </span>
              <SegmentedControl<"strict" | "default_fallback">
                size="sm"
                value={cMode === "default_fallback" ? "default_fallback" : "strict"}
                onChange={setCMode}
                options={[
                  { value: "strict", label: t.protection.strict },
                  { value: "default_fallback", label: t.protection.fallback },
                ]}
              />
            </div>

            {scenarioCNeedsFallbackIdentity && (
              <div className="space-y-2.5 rounded-lg border border-amber-500/35 bg-amber-500/10 p-3 text-[11.5px]">
                <div className="flex items-start gap-2 text-amber-800 dark:text-amber-300">
                  <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                  <span>
                    {zh
                      ? "部分待导入账号未检测到有效的 Git 姓名或邮箱。可在此先填写默认署名；若留空，这些账号将以停用状态导入，方便稍后在「账号档案」逐一补全并启用。"
                      : "Some selected items lack a valid Git name or email. Enter a default identity below, or leave blank to import them as disabled so you can complete and enable each profile afterward."}
                  </span>
                </div>
                <div className="grid gap-2.5 sm:grid-cols-2">
                  <div>
                    <Label>{t.profiles.gitUserName}</Label>
                    <Input
                      value={gitName}
                      placeholder="Alice"
                      onChange={(e) => {
                        userTouchedGitNameRef.current = true;
                        setGitName(e.target.value);
                      }}
                    />
                  </div>
                  <div>
                    <Label>{t.profiles.gitUserEmail}</Label>
                    <Input
                      className="font-mono"
                      type="email"
                      value={gitEmail}
                      placeholder="alice@example.com"
                      onChange={(e) => {
                        userTouchedGitEmailRef.current = true;
                        setGitEmail(e.target.value);
                      }}
                    />
                  </div>
                </div>
              </div>
            )}

            {externalGitHosts.length > 0 && (
              <div className="space-y-2">
                <div className="text-[12px] font-semibold">
                  {t.wizard.gitHostsSection} ({externalGitHosts.length})
                </div>
                {externalGitHosts.map((h) => {
                  const decision = hostDecisions[h.id] ?? "keep";
                  return (
                    <div
                      key={h.id}
                      className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border bg-card p-3"
                    >
                      <div className="min-w-0 flex-1 space-y-0.5">
                        <div className="flex flex-wrap items-center gap-1.5 font-mono text-[12px] font-medium">
                          <span className="truncate">{h.patterns.join(" ")}</span>
                          <PlatformBadge platform={h.platformGuess} />
                        </div>
                        <div className="font-mono text-[11px] text-muted-foreground truncate">
                          {h.hostname || h.patterns[0]}
                          {h.port !== 22 ? `:${h.port}` : ""} ·{" "}
                          {h.identityFiles[0] || (zh ? "默认密钥" : "default key")}
                        </div>
                      </div>
                      <SegmentedControl<"import" | "keep">
                        className="shrink-0"
                        size="sm"
                        value={decision}
                        onChange={(v) => setHostDecisions((p) => ({ ...p, [h.id]: v }))}
                        options={[
                          { value: "import", label: t.wizard.importManaged, icon: Check },
                          { value: "keep", label: t.wizard.keepExternal },
                        ]}
                      />
                    </div>
                  );
                })}
              </div>
            )}

            {externalIncludeIfs.length > 0 && (
              <div className="space-y-2">
                <div className="text-[12px] font-semibold">
                  {t.wizard.includeIfSection} ({externalIncludeIfs.length})
                </div>
                {externalIncludeIfs.map((inc) => {
                  const decision = incDecisions[inc.id] ?? "keep";
                  return (
                    <div
                      key={inc.id}
                      className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border bg-card p-2.5"
                    >
                      <div className="min-w-0 flex-1">
                        <div className="truncate font-mono text-[11.5px] font-medium" title={inc.condition}>
                          {inc.condition}
                        </div>
                        <div className="truncate font-mono text-[10.5px] text-muted-foreground" title={inc.path}>
                          → {inc.path}
                          {inc.resolvedEmail ? ` (${inc.resolvedName ?? ""} <${inc.resolvedEmail}>)` : ""}
                        </div>
                      </div>
                      <SegmentedControl<"import" | "keep">
                        className="shrink-0"
                        size="sm"
                        value={decision}
                        onChange={(v) => setIncDecisions((p) => ({ ...p, [inc.id]: v }))}
                        options={[
                          { value: "import", label: t.wizard.importManaged },
                          { value: "keep", label: t.wizard.keepExternal },
                        ]}
                      />
                    </div>
                  );
                })}
              </div>
            )}

            {externalNonGitHosts.length > 0 && (
              <div className="space-y-1.5 rounded-lg border border-emerald-500/25 bg-emerald-500/5 p-3">
                <div className="flex items-center gap-1.5 text-[12px] font-medium text-emerald-800 dark:text-emerald-300">
                  <ShieldCheck className="h-4 w-4" />
                  {t.wizard.nonGitHostsSection} ({externalNonGitHosts.length})
                </div>
                <p className="text-[11px] leading-relaxed text-emerald-800/85 dark:text-emerald-300/85">
                  {zh
                    ? "这些服务器配置将保持原样不被改动；完成引导后，你可随时在左侧栏「SSH 主机」中按需迁入托管与一键直连。"
                    : "These server blocks stay untouched; after setup you can optionally adopt and manage them anytime under SSH Hosts in the sidebar."}
                </p>
                <div className="flex flex-wrap gap-1.5 pt-1">
                  {externalNonGitHosts.map((h) => (
                    <Badge key={h.id} variant="outline" className="font-mono text-[10.5px]">
                      <Server className="h-3 w-3" />
                      {h.patterns.join(" ")} ({h.reason})
                    </Badge>
                  ))}
                </div>
              </div>
            )}
          </div>
        )}

        {/* Scenario D: Already Managed */}
        {scenario === "already_managed" && (
          <div className="flex flex-col items-center justify-center rounded-lg border border-emerald-500/25 bg-emerald-500/6 py-8 text-center">
            <CheckCircle2 className="mb-2 h-8 w-8 text-emerald-500" />
            <div className="text-[13.5px] font-semibold">
              {zh
                ? `已加载 ${committed.profiles.length} 个 SSHift 托管账号档案`
                : `Loaded ${committed.profiles.length} SSHift managed profile(s)`}
            </div>
            <p className="mt-1 text-[12px] text-muted-foreground">
              {zh
                ? "所有非 Git SSH 配置与区块外手工内容均保持原样。"
                : "All non-Git SSH hosts and external manual sections remain untouched."}
            </p>
          </div>
        )}
      </div>
    </Modal>
  );
}
