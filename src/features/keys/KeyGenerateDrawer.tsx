import { useEffect, useMemo, useRef, useState } from "react";
import {
  AlertCircle,
  ArrowRight,
  Check,
  CheckCircle2,
  ChevronDown,
  Copy,
  ExternalLink,
  KeyRound,
  RefreshCw,
  Server,
  UserPlus,
} from "lucide-react";
import { PlatformIcon } from "@/components/PlatformIcon";
import {
  Badge,
  Button,
  Drawer,
  InfoTip,
  Input,
  SegmentedControl,
  Select,
  Switch,
} from "@/components/ui";
import type { ProfilePrefill } from "@/features/profiles/profilePrefill";
import { api } from "@/lib/ipc";
import {
  PLATFORM_PRESETS,
  cn,
  copyToClipboard,
  deduplicateKeyFilename,
  keyRefMatchesKey,
  normalizeKeyPathForCompare,
  openExternalUrl,
  parseBackendError,
  validateKeyFilename,
} from "@/lib/utils";
import { useAppStore, useI18n } from "@/stores/appStore";
import type { KeyAlgorithm, KeyPurpose, PlatformKind, SshKeyMeta } from "@/types/models";

const PLATFORM_OPTIONS = [
  { value: "github", label: "GitHub" },
  { value: "gitlab", label: "GitLab" },
  { value: "gitee", label: "Gitee" },
  { value: "bitbucket", label: "Bitbucket" },
  { value: "codeup", label: "Codeup" },
] as const;

function sanitizeAsciiTag(raw: string): string {
  return raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, "_")
    .replace(/_+/g, "_")
    .replace(/^_|_$/g, "");
}

function FieldHeader({
  label,
  tip,
  right,
}: {
  label: string;
  tip?: string;
  right?: React.ReactNode;
}) {
  return (
    <div className="mb-1.5 flex items-center justify-between gap-2">
      <div className="flex items-center gap-1 min-w-0">
        <span className="text-[12px] font-medium text-foreground/85">{label}</span>
        {tip && <InfoTip content={tip} />}
      </div>
      {right && <div className="shrink-0">{right}</div>}
    </div>
  );
}

export function KeyGenerateDrawer({
  open,
  onClose,
  emailHint = "",
  defaultPurpose = "git",
  rotateTarget = null,
  onGenerated,
  onCreateProfileWithKey,
  onCreateHostWithKey,
}: {
  open: boolean;
  onClose: () => void;
  emailHint?: string;
  defaultPurpose?: KeyPurpose;
  rotateTarget?: SshKeyMeta | null;
  onGenerated?: (created: SshKeyMeta) => void;
  onCreateProfileWithKey?: (prefill: ProfilePrefill) => void;
  onCreateHostWithKey?: (prefill: {
    keyId: string;
    keyPath: string;
    suggestedName?: string;
  }) => void;
}) {
  const { zh, t } = useI18n();
  const health = useAppStore((s) => s.health);
  const keys = useAppStore((s) => s.keys);
  const committed = useAppStore((s) => s.committedConfig);
  const refreshKeys = useAppStore((s) => s.refreshKeys);
  const syncKeyPurposeLocal = useAppStore((s) => s.syncKeyPurposeLocal);
  const commitOrStage = useAppStore((s) => s.commitOrStage);
  const addToast = useAppStore((s) => s.addToast);

  const isMac = health?.os === "macos";
  const isRotate = Boolean(rotateTarget);
  const isReadOnly = committed.protectionMode === "read_only";
  const readOnlyTip = zh
    ? "当前为只读观察模式，请先前往设置页切换防串号模式"
    : "Exit Read-Only mode in Settings first";

  const existingNames = useMemo(() => keys.map((k) => k.filename), [keys]);
  const existingNameSet = useMemo(
    () => new Set(existingNames.map((n) => n.trim().toLowerCase())),
    [existingNames],
  );

  const [purpose, setPurpose] = useState<KeyPurpose>(defaultPurpose);
  const [algorithm, setAlgorithm] = useState<KeyAlgorithm>("ed25519");
  const [bits, setBits] = useState<number>(4096);
  const [scene, setScene] = useState("personal");
  const [platformTag, setPlatformTag] = useState("github");
  const [accountTag, setAccountTag] = useState("");
  const [filename, setFilename] = useState("id_ed25519_personal_github");
  const [filenameTouched, setFilenameTouched] = useState(false);
  const [comment, setComment] = useState("");
  const [passphrase, setPassphrase] = useState("");
  const [addToAgent, setAddToAgent] = useState(false);
  const [useAppleKeychain, setUseAppleKeychain] = useState(false);
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [busy, setBusy] = useState(false);
  const [createdKey, setCreatedKey] = useState<SshKeyMeta | null>(null);
  const [createdPrefill, setCreatedPrefill] = useState<ProfilePrefill | null>(null);
  const [createdHostPrefill, setCreatedHostPrefill] = useState<{
    keyId: string;
    keyPath: string;
    suggestedName?: string;
  } | null>(null);
  const [copiedPub, setCopiedPub] = useState(false);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const sanitizedAccount = useMemo(() => sanitizeAsciiTag(accountTag), [accountTag]);
  const accountDroppedNonAscii = Boolean(accountTag.trim()) && !sanitizedAccount;

  const baseAutoName = useMemo(() => {
    if (rotateTarget) {
      const dateTag = new Date().toISOString().slice(0, 10).replace(/-/g, "");
      return `${rotateTarget.filename}_${dateTag}`;
    }
    if (purpose === "ssh_host") {
      return sanitizedAccount ? `id_${algorithm}_${sanitizedAccount}` : `id_${algorithm}_vps`;
    }
    const parts = ["id", algorithm, scene, platformTag, sanitizedAccount].filter(Boolean);
    return parts.join("_");
  }, [rotateTarget, purpose, algorithm, scene, platformTag, sanitizedAccount]);

  const suggestedUniqueName = useMemo(
    () => deduplicateKeyFilename(baseAutoName, existingNames),
    [baseAutoName, existingNames],
  );

  useEffect(() => {
    if (!open) {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
        copyTimerRef.current = null;
      }
      return;
    }
    setPurpose(defaultPurpose);
    setPassphrase("");
    setAddToAgent(false);
    setUseAppleKeychain(false);
    setFilenameTouched(false);
    setShowAdvanced(false);
    setCreatedKey(null);
    setCreatedPrefill(null);
    setCreatedHostPrefill(null);
    setCopiedPub(false);
    if (rotateTarget) {
      const algo = rotateTarget.algorithm === "unknown" ? "ed25519" : rotateTarget.algorithm;
      setAlgorithm(algo === "dsa" ? "ed25519" : algo);
      setBits(rotateTarget.bits ?? 4096);
      setComment(rotateTarget.comment || emailHint);
    } else {
      setAlgorithm("ed25519");
      setBits(4096);
      setScene("personal");
      setPlatformTag("github");
      setAccountTag("");
      setComment(emailHint);
    }
    // Sync ~/.ssh/ in case a key was created externally right before opening
    void refreshKeys();
  }, [open, rotateTarget, emailHint, defaultPurpose, refreshKeys]);

  useEffect(() => {
    if (!open || filenameTouched) return;
    setFilename(suggestedUniqueName);
  }, [open, filenameTouched, suggestedUniqueName]);

  const trimmedFilename = filename.trim();
  const formatError = validateKeyFilename(filename);
  const isDuplicate =
    Boolean(trimmedFilename) && !formatError && existingNameSet.has(trimmedFilename.toLowerCase());
  const nextAvailableForInput = useMemo(
    () => (isDuplicate ? deduplicateKeyFilename(trimmedFilename, existingNames) : null),
    [isDuplicate, trimmedFilename, existingNames],
  );
  const wasAutoDeduped =
    !filenameTouched && suggestedUniqueName !== baseAutoName && trimmedFilename === suggestedUniqueName;
  const hasFilenameError = isDuplicate || (filenameTouched && Boolean(formatError));
  const canSubmit = !busy && !isReadOnly && !formatError && !isDuplicate;

  const advancedSummary = useMemo(() => {
    const algoPart =
      algorithm === "ed25519" ? "ED25519" : `${algorithm.toUpperCase()} ${bits}`;
    if (!passphrase && addToAgent) {
      return isMac && useAppleKeychain
        ? `${algoPart} · agent + Keychain`
        : `${algoPart} · ssh-agent`;
    }
    return algoPart;
  }, [algorithm, bits, passphrase, addToAgent, isMac, useAppleKeychain]);

  const handleSubmit = async () => {
    if (!canSubmit) return;
    setBusy(true);
    try {
      const effectiveAgent = addToAgent && !passphrase;
      const effectivePurpose: KeyPurpose | null = isRotate
        ? rotateTarget?.declaredPurpose ??
          (rotateTarget &&
          rotateTarget.hostReferences.length > 0 &&
          rotateTarget.referencedBy.length === 0
            ? "ssh_host"
            : rotateTarget && rotateTarget.referencedBy.length > 0
              ? "git"
              : null)
        : purpose;
      const created = await api.generateKey({
        filename: trimmedFilename,
        algorithm,
        bits:
          algorithm === "rsa"
            ? bits
            : algorithm === "ecdsa"
              ? bits === 384 || bits === 521
                ? bits
                : 256
              : null,
        comment: comment.trim(),
        passphrase,
        addToAgent: effectiveAgent,
        useAppleKeychain: isMac && effectiveAgent && useAppleKeychain,
        purpose: effectivePurpose,
      });
      if (effectivePurpose) {
        syncKeyPurposeLocal(created.filename, effectivePurpose);
      }
      await refreshKeys();
      addToast(
        "success",
        zh ? `已生成密钥 ~/.ssh/${created.filename}` : `Generated key ~/.ssh/${created.filename}`,
      );

      if (rotateTarget) {
        const st = useAppStore.getState();
        const next = structuredClone(st.draftConfig);
        const ci = st.health?.os !== "linux";
        const homeDir = st.health?.homeDir;
        const normCmp = (v: string) => {
          const n = normalizeKeyPathForCompare(v);
          return ci ? n.toLowerCase() : n;
        };
        let replacedEndpoints = 0;
        let replacedSigning = 0;
        let replacedHosts = 0;
        const oldPubCandidates = new Set<string>(
          [
            `${rotateTarget.displayPath}.pub`,
            `${rotateTarget.path}.pub`,
            rotateTarget.publicKeyPath ?? "",
          ]
            .filter(Boolean)
            .map(normCmp),
        );
        const newPubDisplay = `${created.displayPath}.pub`;
        for (const p of next.profiles) {
          for (const ep of p.endpoints) {
            if (
              keyRefMatchesKey(rotateTarget, ep.keyId, ep.keyPath, {
                caseInsensitive: ci,
                homeDir,
              })
            ) {
              ep.keyId = created.id;
              ep.keyPath = created.displayPath;
              replacedEndpoints++;
            }
          }
          const signingNorm = normCmp(p.signingKeyPath ?? "");
          if (signingNorm && oldPubCandidates.has(signingNorm)) {
            p.signingKeyPath = newPubDisplay;
            replacedSigning++;
          }
        }
        for (const h of next.sshHosts ?? []) {
          if (
            keyRefMatchesKey(rotateTarget, h.keyId, h.keyPath, {
              caseInsensitive: ci,
              homeDir,
            })
          ) {
            h.keyId = created.id;
            h.keyPath = created.displayPath;
            replacedHosts++;
          }
        }
        onClose();
        if (replacedEndpoints > 0 || replacedSigning > 0 || replacedHosts > 0) {
          const partsZh: string[] = [];
          const partsEn: string[] = [];
          if (replacedEndpoints > 0) {
            partsZh.push(`${replacedEndpoints} 个端点`);
            partsEn.push(`${replacedEndpoints} endpoint(s)`);
          }
          if (replacedHosts > 0) {
            partsZh.push(`${replacedHosts} 台 SSH 主机`);
            partsEn.push(`${replacedHosts} SSH host(s)`);
          }
          if (replacedSigning > 0) {
            partsZh.push(`${replacedSigning} 处签名公钥`);
            partsEn.push(`${replacedSigning} signing key(s)`);
          }
          await commitOrStage({
            nextConfig: next,
            reason: zh
              ? `密钥轮换：${rotateTarget.filename} → ${created.filename}（更新 ${partsZh.join("、")}）`
              : `Rotate key: ${rotateTarget.filename} → ${created.filename} (${partsEn.join(", ")})`,
            forceDiff: true,
          });
        }
      } else if (purpose === "ssh_host" && onCreateHostWithKey) {
        setCreatedKey(created);
        setCreatedPrefill(null);
        setCreatedHostPrefill({
          keyId: created.id,
          keyPath: created.displayPath,
          suggestedName: sanitizedAccount ? sanitizedAccount.replace(/_/g, "-") : undefined,
        });
      } else if (purpose === "git" && onCreateProfileWithKey) {
        const resolvedPlatform: PlatformKind =
          platformTag === "github" ||
          platformTag === "gitlab" ||
          platformTag === "gitee" ||
          platformTag === "bitbucket"
            ? platformTag
            : "custom";
        setCreatedKey(created);
        setCreatedHostPrefill(null);
        setCreatedPrefill({
          keyId: created.id,
          keyPath: created.displayPath,
          platform: resolvedPlatform,
          hostname: platformTag === "codeup" ? "codeup.aliyun.com" : undefined,
          email: comment.trim() || undefined,
          accountTag: sanitizedAccount || undefined,
          scene,
        });
      } else {
        onGenerated?.(created);
        onClose();
      }
    } catch (err) {
      addToast("error", parseBackendError(err).message);
    } finally {
      setBusy(false);
    }
  };

  const optionalLabel = (
    <span className="text-[11px] text-muted-foreground/70">{zh ? "选填" : "Optional"}</span>
  );

  const orderedUploadPlatforms = useMemo(() => {
    const all: Array<"github" | "gitlab" | "gitee" | "bitbucket"> = [
      "github",
      "gitlab",
      "gitee",
      "bitbucket",
    ];
    const picked = createdPrefill?.platform;
    if (picked && picked !== "custom") {
      return [picked, ...all.filter((p) => p !== picked)];
    }
    return all;
  }, [createdPrefill?.platform]);

  const handleCopyCreatedPub = async () => {
    if (!createdKey?.publicKeyText) return;
    const ok = await copyToClipboard(createdKey.publicKeyText);
    if (!ok) {
      addToast("error", zh ? "复制失败，请重试" : "Failed to copy to clipboard");
      return;
    }
    setCopiedPub(true);
    addToast("success", `${t.common.copied}: ${createdKey.filename}.pub`);
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
    }
    copyTimerRef.current = window.setTimeout(() => {
      copyTimerRef.current = null;
      setCopiedPub(false);
    }, 1800);
  };

  return (
    <Drawer
      open={open}
      onClose={busy ? undefined : onClose}
      title={
        createdKey
          ? zh
            ? "密钥已生成"
            : "Key Generated"
          : isRotate
            ? t.keys.rotateTitle
            : t.keys.drawerTitle
      }
      subtitle={
        createdKey
          ? createdKey.displayPath
          : isRotate
            ? `${rotateTarget?.filename} → ${trimmedFilename || "..."}`
            : `~/.ssh/${trimmedFilename || "id_ed25519"}`
      }
      widthClass="max-w-[440px]"
      footer={
        createdKey ? (
          <>
            <Button variant="ghost" size="sm" onClick={onClose}>
              {zh ? "稍后再说" : "Done"}
            </Button>
            {onCreateHostWithKey && createdHostPrefill && (
              <Button
                size="sm"
                disabled={isReadOnly}
                title={isReadOnly ? readOnlyTip : undefined}
                onClick={() => {
                  const nextPrefill = createdHostPrefill;
                  onClose();
                  onCreateHostWithKey(nextPrefill);
                }}
              >
                <Server className="h-3.5 w-3.5" />
                {zh ? "用此密钥新增 SSH 主机" : "Add SSH Host with Key"}
                <ArrowRight className="h-3.5 w-3.5" />
              </Button>
            )}
            {onCreateProfileWithKey && createdPrefill && (
              <Button
                size="sm"
                disabled={isReadOnly}
                title={isReadOnly ? readOnlyTip : undefined}
                onClick={() => {
                  const nextPrefill = createdPrefill;
                  onClose();
                  onCreateProfileWithKey(nextPrefill);
                }}
              >
                <UserPlus className="h-3.5 w-3.5" />
                {zh ? "用此密钥新建账号" : "Create Profile with Key"}
                <ArrowRight className="h-3.5 w-3.5" />
              </Button>
            )}
          </>
        ) : (
          <>
            <span className="text-[11px] text-muted-foreground">
              {zh ? "私钥仅存本机，绝不读取" : "Private key stays local"}
            </span>
            <div className="flex items-center gap-2 shrink-0">
              <Button variant="ghost" size="sm" disabled={busy} onClick={onClose}>
                {t.common.cancel}
              </Button>
              <Button
                size="sm"
                disabled={!canSubmit}
                title={isReadOnly ? readOnlyTip : undefined}
                onClick={() => void handleSubmit()}
              >
                {isRotate ? (
                  <RefreshCw className="h-3.5 w-3.5" />
                ) : (
                  <KeyRound className="h-3.5 w-3.5" />
                )}
                {busy
                  ? t.common.loading
                  : isRotate
                    ? t.keys.rotateSubmit
                    : t.keys.generateSubmit}
              </Button>
            </div>
          </>
        )
      }
    >
      {createdKey ? (
        <div className="space-y-4">
          <div className="flex items-start gap-2.5 rounded-[10px] border border-emerald-500/25 bg-emerald-500/[0.06] px-3.5 py-3">
            <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-emerald-600 dark:text-emerald-400" />
            <div className="min-w-0 space-y-1">
              <div className="text-[12.5px] font-medium text-foreground">
                {zh ? "密钥对已安全保存至本地" : "Key pair saved locally"}
              </div>
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="font-mono text-[11.5px] text-muted-foreground truncate">
                  {createdKey.filename}
                </span>
                <Badge variant="outline" className="font-mono uppercase">
                  {createdKey.algorithm}
                  {createdKey.bits ? ` · ${createdKey.bits}` : ""}
                </Badge>
                <Badge
                  variant="success"
                  title={
                    zh
                      ? `仅当前用户可读写（${createdKey.permissionMode}）`
                      : `Owner-only (${createdKey.permissionMode})`
                  }
                >
                  {zh ? "权限安全" : "Perm OK"}
                </Badge>
              </div>
            </div>
          </div>

          {/* Step 1: Copy public key & upload */}
          <div className="space-y-2">
            <div className="flex items-center justify-between gap-2">
              <span className="text-[12px] font-medium text-foreground/90">
                {createdHostPrefill
                  ? zh
                    ? "1. 复制公钥并填到 VPS / 服务器"
                    : "1. Copy & paste public key to your VPS / server"
                  : zh
                    ? "1. 复制公钥并添加到代码平台"
                    : "1. Copy & add public key to host"}
              </span>
              {createdKey.publicKeyText && (
                <Button variant="outline" size="xs" onClick={() => void handleCopyCreatedPub()}>
                  {copiedPub ? (
                    <Check className="h-3 w-3 text-emerald-600 dark:text-emerald-400" />
                  ) : (
                    <Copy className="h-3 w-3" />
                  )}
                  {copiedPub ? t.common.copied : t.keys.copyPub}
                </Button>
              )}
            </div>
            {createdKey.publicKeyText && (
              <pre className="max-h-[108px] overflow-auto rounded-[8px] border border-border bg-muted/35 p-2.5 font-mono text-[10.5px] leading-relaxed text-foreground/85 break-all whitespace-pre-wrap select-all">
                {createdKey.publicKeyText}
              </pre>
            )}
            {!createdHostPrefill && (
              <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                {orderedUploadPlatforms.map((pk, idx) => (
                  <Button
                    key={pk}
                    variant={idx === 0 && createdPrefill?.platform === pk ? "secondary" : "outline"}
                    size="xs"
                    onClick={() =>
                      void openExternalUrl(PLATFORM_PRESETS[pk].keySettingsUrl).catch((err) =>
                        addToast("error", parseBackendError(err).message),
                      )
                    }
                  >
                    <PlatformIcon platform={pk} className="h-3 w-3 opacity-80" />
                    {PLATFORM_PRESETS[pk].label}
                    <ExternalLink className="h-2.5 w-2.5 opacity-55" />
                  </Button>
                ))}
              </div>
            )}
          </div>

          <div className="h-px bg-border/80" />

          {/* Step 2: Hint to bind profile or SSH host */}
          <div className="space-y-1 text-[12px]">
            <div className="font-medium text-foreground/90">
              {createdHostPrefill
                ? zh
                  ? "2. 绑定到 SSH 主机（可选，可等服务器开通后再填）"
                  : "2. Add an SSH Host (optional — add once your VPS IP is ready)"
                : zh
                  ? "2. 绑定到账号档案"
                  : "2. Link to a Git profile"}
            </div>
            <p className="text-[11.5px] leading-relaxed text-muted-foreground">
              {createdHostPrefill
                ? zh
                  ? "这把密钥已标记为「SSH 主机」用途，不会出现在新建 Git 账号的默认选项中。拿到服务器 IP 后，随时可点右下角或右上角「SSH 主机」添加连接。"
                  : "Marked as an SSH Host key (hidden by default in Git profile dropdowns). Add the host now or later via the top-right SSH Hosts drawer."
                : isReadOnly
                  ? zh
                    ? "当前处于只读观察模式，切换防串号模式后可在「SSH 密钥」卡片上随时一键关联账号。"
                    : "You're in Read-Only mode. Exit it to create a profile linked to this key anytime."
                  : zh
                    ? "点击右下角「用此密钥新建账号」，将自动回填这把私钥、平台与邮箱。"
                    : "Click \"Create Profile with Key\" below to pre-fill this key, platform, and email."}
            </p>
          </div>
        </div>
      ) : (
      <div className="space-y-4">
        {isRotate && rotateTarget && (
          <div className="rounded-[9px] border border-border bg-muted/45 px-3 py-2.5 text-[12px] text-foreground">
            <p className="leading-relaxed">{t.keys.rotateDesc}</p>
            <p className="mt-1 font-mono text-[11px] text-muted-foreground tabular-nums">
              {rotateTarget.referencedBy.length > 0 && (
                <span>
                  {rotateTarget.referencedBy.length}{" "}
                  {zh ? "个 Git 端点" : "Git endpoint(s)"}
                </span>
              )}
              {rotateTarget.referencedBy.length > 0 && rotateTarget.hostReferences.length > 0 && " · "}
              {rotateTarget.hostReferences.length > 0 && (
                <span>
                  {rotateTarget.hostReferences.length}{" "}
                  {zh ? "台 SSH 主机" : "SSH host(s)"}
                </span>
              )}{" "}
              {zh ? "将同步更新" : "will update"}
            </p>
          </div>
        )}

        {/* Naming group */}
        <div className="space-y-3.5">
          {!isRotate && (
            <>
              <div>
                <FieldHeader
                  label={zh ? "密钥用途" : "Key Purpose"}
                  tip={
                    zh
                      ? "按用途自动隔离：选择「SSH 主机 / VPS」生成的密钥会在密钥页标明主机用途，且新建 Git 账号时默认隐藏不干扰。"
                      : "Keys created for SSH Hosts are labeled as server keys and hidden by default in Git profile dropdowns."
                  }
                />
                <SegmentedControl<KeyPurpose>
                  value={purpose}
                  onChange={(next) => {
                    setPurpose(next);
                    setFilenameTouched(false);
                  }}
                  options={[
                    { value: "git", label: zh ? "Git 平台账号" : "Git Platform" },
                    { value: "ssh_host", label: zh ? "SSH 主机 / VPS" : "SSH Host / VPS" },
                  ]}
                />
              </div>

              {purpose === "git" ? (
                <>
                  <div className="grid grid-cols-2 gap-3">
                    <div>
                      <FieldHeader label={t.keys.scene} />
                      <Select
                        value={scene}
                        onChange={(e) => {
                          setScene(e.target.value);
                          setFilenameTouched(false);
                        }}
                      >
                        <option value="personal">{t.keys.scenePersonal}</option>
                        <option value="work">{t.keys.sceneWork}</option>
                        <option value="client">{t.keys.sceneClient}</option>
                        <option value="oss">{t.keys.sceneOss}</option>
                      </Select>
                    </div>

                    <div>
                      <FieldHeader label={t.keys.platformTag} tip={t.keys.namingNote} />
                      <Select
                        value={platformTag}
                        onChange={(e) => {
                          setPlatformTag(e.target.value);
                          setFilenameTouched(false);
                        }}
                      >
                        {PLATFORM_OPTIONS.map((p) => (
                          <option key={p.value} value={p.value}>
                            {p.value === "codeup"
                              ? zh
                                ? "Codeup (阿里云)"
                                : "Codeup (Alibaba Cloud)"
                              : p.label}
                          </option>
                        ))}
                        <option value="">{t.keys.platformNone}</option>
                      </Select>
                    </div>
                  </div>

                  <div>
                    <FieldHeader label={t.keys.accountTag} right={optionalLabel} />
                    <Input
                      className="font-mono"
                      value={accountTag}
                      placeholder={
                        zh
                          ? "如 alice / dev2，自动拼到文件名末尾"
                          : "e.g. alice / dev2 (appended to filename)"
                      }
                      onChange={(e) => {
                        setAccountTag(e.target.value);
                        setFilenameTouched(false);
                      }}
                    />
                    {accountDroppedNonAscii && (
                      <p className="mt-1 text-[11px] text-muted-foreground">
                        {zh
                          ? "仅支持英文与数字自动拼接，可直接修改下方文件名"
                          : "ASCII letters/numbers only — edit the filename directly below"}
                      </p>
                    )}
                  </div>
                </>
              ) : (
                <div>
                  <FieldHeader
                    label={zh ? "服务器 / VPS 标识" : "Server / VPS Tag"}
                    right={optionalLabel}
                  />
                  <Input
                    className="font-mono"
                    value={accountTag}
                    placeholder={
                      zh
                        ? "如 dmit / prod-hk，自动生成 id_ed25519_dmit"
                        : "e.g. dmit / prod-hk -> id_ed25519_dmit"
                    }
                    onChange={(e) => {
                      setAccountTag(e.target.value);
                      setFilenameTouched(false);
                    }}
                  />
                  {accountDroppedNonAscii && (
                    <p className="mt-1 text-[11px] text-muted-foreground">
                      {zh
                        ? "仅支持英文与数字自动拼接，可直接修改下方文件名"
                        : "ASCII letters/numbers only — edit the filename directly below"}
                    </p>
                  )}
                </div>
              )}
            </>
          )}

          <div>
            <FieldHeader
              label={t.keys.filename}
              right={
                filenameTouched && !isRotate ? (
                  <button
                    type="button"
                    onClick={() => setFilenameTouched(false)}
                    className="text-[11px] text-muted-foreground hover:text-foreground underline underline-offset-2 cursor-pointer"
                  >
                    {zh ? "恢复自动命名" : "Reset"}
                  </button>
                ) : wasAutoDeduped ? (
                  <span className="rounded bg-muted px-1.5 py-[1px] text-[10.5px] text-muted-foreground">
                    {zh ? "已自动避重" : "Auto-numbered"}
                  </span>
                ) : (
                  <span className="font-mono text-[10.5px] text-muted-foreground/65">
                    + .pub
                  </span>
                )
              }
            />
            <div
              className={cn(
                "flex h-[32px] w-full items-center overflow-hidden rounded-[7px] border bg-card transition-colors shadow-[inset_0_1px_1.5px_rgba(0,0,0,0.03)] dark:shadow-[inset_0_1px_2px_rgba(0,0,0,0.22)] focus-within:ring-2",
                hasFilenameError
                  ? "border-destructive focus-within:border-destructive focus-within:ring-destructive/20"
                  : "border-input focus-within:border-foreground/30 focus-within:ring-ring",
              )}
            >
              <span className="flex h-full shrink-0 items-center border-r border-border bg-muted/55 px-2.5 font-mono text-[11.5px] text-muted-foreground select-none">
                ~/.ssh/
              </span>
              <input
                type="text"
                value={filename}
                spellCheck={false}
                autoComplete="off"
                onChange={(e) => {
                  setFilenameTouched(true);
                  setFilename(e.target.value);
                }}
                className="h-full min-w-0 flex-1 bg-transparent px-2.5 font-mono text-[12.5px] text-foreground placeholder:text-muted-foreground/50 focus:outline-none"
              />
            </div>

            {isDuplicate ? (
              <div className="mt-1.5 flex flex-wrap items-center gap-x-2 gap-y-1 text-[11px] text-destructive">
                <span className="inline-flex items-center gap-1">
                  <AlertCircle className="h-3 w-3 shrink-0" />
                  {zh ? "已存在同名密钥，不能覆盖" : "Filename already exists"}
                </span>
                {nextAvailableForInput && (
                  <button
                    type="button"
                    onClick={() => setFilename(nextAvailableForInput)}
                    className="font-mono underline underline-offset-2 hover:opacity-80 cursor-pointer"
                  >
                    {zh ? `改为 ${nextAvailableForInput}` : `Use ${nextAvailableForInput}`}
                  </button>
                )}
              </div>
            ) : filenameTouched && formatError === "invalid" ? (
              <p className="mt-1.5 inline-flex items-center gap-1 text-[11px] text-destructive">
                <AlertCircle className="h-3 w-3 shrink-0" />
                {zh
                  ? "不能包含空格、斜杠、..、开头 . 或 .pub 后缀"
                  : "No spaces, slashes, '..', leading '.', or '.pub'"}
              </p>
            ) : filenameTouched && formatError === "reserved" ? (
              <p className="mt-1.5 inline-flex items-center gap-1 text-[11px] text-destructive">
                <AlertCircle className="h-3 w-3 shrink-0" />
                {zh
                  ? `「${trimmedFilename}」为系统保留文件名`
                  : `"${trimmedFilename}" is a reserved filename`}
              </p>
            ) : null}
          </div>
        </div>

        <div className="h-px bg-border/80" />

        {/* Identity & security group */}
        <div className="space-y-3.5">
          <div>
            <FieldHeader
              label={
                purpose === "ssh_host"
                  ? zh
                    ? "公钥备注（-C）"
                    : "Public Key Comment (-C)"
                  : t.keys.comment
              }
              tip={
                purpose === "ssh_host"
                  ? zh
                    ? "仅写在 .pub 末尾方便辨认（如设备或服务器名），不参与加密也不影响登录认证，可留空。"
                    : "Appended to the end of .pub for human identification only; does not affect authentication and can be left blank."
                  : t.keys.commentHint
              }
              right={optionalLabel}
            />
            <Input
              className="font-mono"
              value={comment}
              placeholder={
                purpose === "ssh_host"
                  ? zh
                    ? "如 macbook-dmit（可留空）"
                    : "e.g. macbook-dmit (optional)"
                  : "alice@example.com"
              }
              onChange={(e) => setComment(e.target.value)}
            />
          </div>

          <div>
            <FieldHeader
              label={t.keys.passphraseInput}
              tip={
                purpose === "ssh_host"
                  ? zh
                    ? "不是服务器登录密码。留空则免密登录；设置后可防止本地私钥文件被盗用。"
                    : "Not your server login password. Leave blank for passwordless login, or set one to lock the local key file."
                  : t.keys.passphraseHint
              }
              right={optionalLabel}
            />
            <Input
              type="password"
              value={passphrase}
              placeholder={
                purpose === "ssh_host"
                  ? zh
                    ? "留空则免密登录"
                    : "Leave blank for no passphrase"
                  : zh
                    ? "留空则免密推送"
                    : "Leave blank for no passphrase"
              }
              onChange={(e) => setPassphrase(e.target.value)}
            />
          </div>
        </div>

        {/* Collapsible advanced options */}
        <div className="rounded-[9px] border border-border bg-muted/20 overflow-hidden">
          <button
            type="button"
            onClick={() => setShowAdvanced((v) => !v)}
            className="flex w-full items-center justify-between gap-2 px-3 py-2.5 text-left transition-colors hover:bg-muted/45 cursor-pointer"
          >
            <span className="text-[12px] font-medium text-foreground/85">
              {t.keys.advancedTitle}
            </span>
            <span className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
              <span className="font-mono">{advancedSummary}</span>
              <ChevronDown
                className={cn(
                  "h-3.5 w-3.5 transition-transform duration-150",
                  showAdvanced && "rotate-180",
                )}
              />
            </span>
          </button>

          {showAdvanced && (
            <div className="divide-y divide-border/70 border-t border-border">
              <div className="grid grid-cols-2 gap-3 p-3">
                <div className={algorithm === "ed25519" ? "col-span-2" : undefined}>
                  <FieldHeader label={t.keys.algoLabel} tip={t.keys.algoHint} />
                  <Select
                    value={algorithm}
                    onChange={(e) => {
                      const v = e.target.value as KeyAlgorithm;
                      setAlgorithm(v);
                      if (v === "rsa") setBits(4096);
                      if (v === "ecdsa") setBits(256);
                    }}
                  >
                    <option value="ed25519">ED25519 ({t.common.recommended})</option>
                    <option value="rsa">RSA</option>
                    <option value="ecdsa">ECDSA</option>
                  </Select>
                </div>

                {algorithm === "rsa" && (
                  <div>
                    <FieldHeader label={zh ? "密钥长度" : "Key Bits"} />
                    <Select value={bits} onChange={(e) => setBits(Number(e.target.value))}>
                      <option value={4096}>4096 ({t.common.recommended})</option>
                      <option value={3072}>3072</option>
                      <option value={2048}>2048</option>
                    </Select>
                  </div>
                )}

                {algorithm === "ecdsa" && (
                  <div>
                    <FieldHeader label={zh ? "曲线位数" : "Curve Bits"} />
                    <Select value={bits} onChange={(e) => setBits(Number(e.target.value))}>
                      <option value={256}>256</option>
                      <option value={384}>384</option>
                      <option value={521}>521</option>
                    </Select>
                  </div>
                )}
              </div>

              <div className="flex items-center justify-between gap-3 px-3 py-2.5">
                <div className="flex items-center gap-1 min-w-0">
                  <span
                    className={cn(
                      "text-[12px]",
                      passphrase ? "text-muted-foreground/55" : "text-foreground/90",
                    )}
                  >
                    {t.keys.addToAgent}
                  </span>
                  <InfoTip content={t.keys.addToAgentHint} />
                </div>
                <Switch
                  checked={addToAgent && !passphrase}
                  disabled={Boolean(passphrase)}
                  onCheckedChange={(checked) => {
                    setAddToAgent(checked);
                    if (!checked) setUseAppleKeychain(false);
                  }}
                />
              </div>

              {isMac && (
                <div className="flex items-center justify-between gap-3 px-3 py-2.5">
                  <div className="flex items-center gap-1 min-w-0">
                    <span
                      className={cn(
                        "text-[12px]",
                        passphrase || !addToAgent
                          ? "text-muted-foreground/55"
                          : "text-foreground/90",
                      )}
                    >
                      {t.keys.useAppleKeychain}
                    </span>
                    <InfoTip content={t.keys.useAppleKeychainHint} />
                  </div>
                  <Switch
                    checked={useAppleKeychain && addToAgent && !passphrase}
                    disabled={Boolean(passphrase) || !addToAgent}
                    onCheckedChange={setUseAppleKeychain}
                  />
                </div>
              )}
            </div>
          )}
        </div>
      </div>
      )}
    </Drawer>
  );
}
