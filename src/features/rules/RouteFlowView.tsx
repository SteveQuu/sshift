import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  ArrowRight,
  ArrowUpRight,
  CheckCircle2,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  Folder,
  FolderOpen,
  Globe,
  KeyRound,
  Lock,
  RotateCcw,
  Search,
  ShieldAlert,
  Sparkles,
  UserCheck,
  X,
} from "lucide-react";
import { PlatformIcon } from "@/components/PlatformIcon";
import { Badge, Button, Card, Input } from "@/components/ui";
import { cn, matchSshKeyMeta } from "@/lib/utils";
import type {
  GitIncludeRule,
  ManagedConfig,
  Protocol,
  RouteTestResult,
  SshEndpoint,
  SshKeyMeta,
  ValidationIssue,
} from "@/types/models";
import type { DemoScenario } from "./demoTopology";

interface RuleNode {
  id: string;
  col: 0;
  profileId: string;
  color: string;
  kind: "gitdir" | "remote_url";
  title: string;
  subtitle: string;
  orderLabel: string;
  protocols: Protocol[];
  sortKeys: string[];
  enabled: boolean;
  isCustom: boolean;
}

interface ProfileNode {
  id: string;
  col: 1;
  profileId: string;
  color: string;
  name: string;
  gitUserName: string;
  gitUserEmail: string;
  enabled: boolean;
  isFallback: boolean;
  ruleCount: number;
}

interface EndpointNode {
  id: string;
  col: 2;
  profileId: string;
  endpointId: string;
  color: string;
  platform: SshEndpoint["platform"];
  hostname: string;
  port: number;
  user: string;
  isDefaultHost: boolean;
  aliases: string[];
  mechanismLabel: string;
  enabled: boolean;
  severity: "none" | "warning" | "error";
  issueText: string | null;
}

interface TargetNode {
  id: string;
  col: 3;
  keyPath: string;
  keyFilename: string;
  matchedKeyId: string | null;
  algorithm: string | null;
  permissionOk: boolean;
  hasKey: boolean;
  serverLabel: string;
  enabled: boolean;
}

interface FlowEdge {
  id: string;
  from: string;
  to: string;
  color: string;
  enabled: boolean;
  conflict: boolean;
  ruleSortKeys?: string[];
  profileId: string;
  endpointId?: string;
}

interface MeasuredEdge {
  edge: FlowEdge;
  d: string;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
}

interface QuickSample {
  id: string;
  label: string;
  input: string;
  color?: string;
  hint?: string;
}

export interface RouteFlowViewProps {
  zh: boolean;
  config: ManagedConfig;
  rules: GitIncludeRule[];
  keys: SshKeyMeta[];
  issues: ValidationIssue[];
  testResult: RouteTestResult | null;
  testInput: string;
  autoSlashedUrl?: string | null;
  testing: boolean;
  placeholder: string;
  pickDirLabel: string;
  isDemo: boolean;
  demoScenarios: DemoScenario[];
  onInputChange: (value: string) => void;
  onPickDir: () => void;
  onToggleDemo: (demo: boolean) => void;
  onRunSample: (input?: string) => void;
  onClearTest: () => void;
  onOpenProfile: (profileId: string) => void;
  onOpenKey: (keyId: string) => void;
}

function keyBasename(path: string): string {
  const norm = path.trim().replace(/\\/g, "/");
  if (!norm) return "";
  const parts = norm.split("/");
  return parts[parts.length - 1] || norm;
}

function normalizePathKey(path: string): string {
  return path.trim().replace(/\\/g, "/").replace(/^~\//, "").toLowerCase();
}

function formatProtocol(p: Protocol): string {
  if (p === "ssh") return "ssh://";
  if (p === "scp") return "git@:";
  return "https://";
}

function matchKeyMeta(keyPath: string, keys: SshKeyMeta[], keyId?: string): SshKeyMeta | null {
  return matchSshKeyMeta(keys, keyId, keyPath) ?? null;
}

function toRuleSampleInput(r: GitIncludeRule): string {
  if (r.kind === "remote_url") {
    let sample = r.pattern;
    if (sample.endsWith("/**")) sample = `${sample.slice(0, -3)}/demo.git`;
    else if (sample.endsWith("/*")) sample = `${sample.slice(0, -2)}/demo.git`;
    return sample.replace(":*/", ":team/").replace("/*/", "/team/");
  }
  const base = r.pattern.replace(/\/+$/, "");
  return `${base}/demo-repo`;
}

function buildLiveSamples(config: ManagedConfig, rules: GitIncludeRule[], zh: boolean): QuickSample[] {
  const samples: QuickSample[] = [];
  const seen = new Set<string>();
  const push = (label: string, input: string, color?: string) => {
    const k = input.toLowerCase();
    if (seen.has(k) || samples.length >= 4) return false;
    seen.add(k);
    samples.push({ id: `live-${samples.length}`, label, input, color });
    return true;
  };

  // Group enabled rules per profile (preferring remote_url first so SSH routing shows clearly)
  const queues = new Map<string, GitIncludeRule[]>();
  const profileOrder: string[] = [];
  for (const r of rules) {
    if (!r.enabled || r.external) continue;
    let q = queues.get(r.profileId);
    if (!q) {
      q = [];
      queues.set(r.profileId, q);
      profileOrder.push(r.profileId);
    }
    q.push(r);
  }
  for (const q of queues.values()) {
    q.sort((a, b) => Number(b.kind === "remote_url") - Number(a.kind === "remote_url"));
  }

  // Round-robin across profiles so every account gets represented before repeating one
  let progressed = true;
  const usedKindsByProfile = new Map<string, Set<string>>();
  while (samples.length < 4 && progressed) {
    progressed = false;
    for (const pid of profileOrder) {
      if (samples.length >= 4) break;
      const q = queues.get(pid);
      if (!q || q.length === 0) continue;
      const usedKinds = usedKindsByProfile.get(pid) ?? new Set<string>();
      const diverseIdx = q.findIndex((r) => !usedKinds.has(r.kind));
      const [picked] = q.splice(diverseIdx >= 0 ? diverseIdx : 0, 1);
      usedKinds.add(picked.kind);
      usedKindsByProfile.set(pid, usedKinds);
      if (push(picked.profileName, toRuleSampleInput(picked), picked.profileColor)) {
        progressed = true;
      } else if (q.length > 0) {
        progressed = true;
      }
    }
  }

  if (samples.length < 3 && config.profiles.some((p) => p.enabled)) {
    const firstHost = config.profiles.find((p) => p.enabled)?.endpoints[0]?.hostname.trim();
    if (firstHost) {
      push(zh ? "未匹配示例" : "Unmatched sample", `git@${firstHost}:unknown-org/demo.git`);
    }
  }
  return samples;
}

export function RouteFlowView({
  zh,
  config,
  rules,
  keys,
  issues,
  testResult,
  testInput,
  autoSlashedUrl,
  testing,
  placeholder,
  pickDirLabel,
  isDemo,
  demoScenarios,
  onInputChange,
  onPickDir,
  onToggleDemo,
  onRunSample,
  onClearTest,
  onOpenProfile,
  onOpenKey,
}: RouteFlowViewProps) {
  const [hoveredNodeId, setHoveredNodeId] = useState<string | null>(null);
  const [lockedNodeId, setLockedNodeId] = useState<string | null>(null);
  const [hitsExpanded, setHitsExpanded] = useState(false);
  const [measured, setMeasured] = useState<MeasuredEdge[]>([]);
  const [canvasSize, setCanvasSize] = useState({ width: 0, height: 0 });

  const canvasRef = useRef<HTMLDivElement | null>(null);
  const canvasScrollRef = useRef<HTMLDivElement | null>(null);
  const [canvasOverflowRight, setCanvasOverflowRight] = useState(false);
  const nodeElsRef = useRef(new Map<string, HTMLDivElement>());
  const nodeRefCallbacksRef = useRef(new Map<string, (el: HTMLDivElement | null) => void>());
  const samplesScrollRef = useRef<HTMLDivElement | null>(null);
  const [sampleScroll, setSampleScroll] = useState({ left: false, right: false });

  const syncCanvasOverflow = useCallback(() => {
    const el = canvasScrollRef.current;
    if (!el) {
      setCanvasOverflowRight(false);
      return;
    }
    const right = el.scrollLeft + el.clientWidth < el.scrollWidth - 2;
    setCanvasOverflowRight((prev) => (prev === right ? prev : right));
  }, []);

  useEffect(() => {
    setHitsExpanded(false);
    setLockedNodeId(null);
  }, [testResult?.input, isDemo]);

  useEffect(() => {
    if (!lockedNodeId) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setLockedNodeId(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [lockedNodeId]);

  const fallbackProfileId = useMemo(() => {
    if (config.protectionMode !== "default_fallback") return null;
    const explicit = config.defaultProfileId
      ? config.profiles.find((p) => p.id === config.defaultProfileId && p.enabled)
      : undefined;
    return (explicit ?? config.profiles.find((p) => p.enabled))?.id ?? null;
  }, [config]);

  const graph = useMemo(() => {
    const ruleNodes: RuleNode[] = [];
    const profileNodes: ProfileNode[] = [];
    const endpointNodes: EndpointNode[] = [];
    const targetNodes: TargetNode[] = [];
    const targetMap = new Map<string, TargetNode>();
    const edges: FlowEdge[] = [];
    const edgeSet = new Set<string>();
    const addEdge = (e: FlowEdge) => {
      if (edgeSet.has(e.id)) return;
      edgeSet.add(e.id);
      edges.push(e);
    };

    const profileMap = new Map(config.profiles.map((p) => [p.id, p]));
    const ruleCountByProfile = new Map<string, number>();

    // Collapse auto-generated protocol / case variants belonging to the same profile scope
    const scopeBuckets = new Map<string, GitIncludeRule[]>();
    const bucketOrder: string[] = [];
    for (const r of rules) {
      if (r.external) continue;
      ruleCountByProfile.set(r.profileId, (ruleCountByProfile.get(r.profileId) ?? 0) + 1);
      const bucketKey =
        r.autoGenerated && r.scopeId
          ? `scope::${r.profileId}::${r.kind}::${r.scopeId}`
          : `single::${r.sortKey || r.id}`;
      const list = scopeBuckets.get(bucketKey);
      if (list) {
        list.push(r);
      } else {
        scopeBuckets.set(bucketKey, [r]);
        bucketOrder.push(bucketKey);
      }
    }

    for (const bKey of bucketOrder) {
      const list = scopeBuckets.get(bKey)!;
      const first = list[0];
      const prof = profileMap.get(first.profileId);
      const scope =
        first.autoGenerated && first.scopeId
          ? prof?.scopes.find((s) => s.id === first.scopeId)
          : undefined;
      const protocols: Protocol[] = [];
      for (const r of list) {
        if (r.protocol && !protocols.includes(r.protocol)) protocols.push(r.protocol);
      }
      const indices = list.map((r) => r.orderIndex + 1).sort((a, b) => a - b);
      const orderLabel =
        indices.length === 1 ? `#${indices[0]}` : `#${indices[0]}–${indices[indices.length - 1]}`;

      let title = first.pattern;
      let subtitle =
        first.kind === "gitdir"
          ? zh
            ? "按本地文件夹"
            : "Local folder"
          : zh
            ? "按远程仓库地址"
            : "Remote URL";

      if (scope && scope.values.length > 0) {
        const extra = scope.values.length > 1 ? ` +${scope.values.length - 1}` : "";
        if (scope.kind === "gitdir") {
          title = `${scope.values[0]}${extra}`;
          subtitle = zh ? "本地目录" : "Folder";
        } else if (scope.kind === "owner_group") {
          title = `${scope.values[0]}${extra}`;
          subtitle = zh ? "仓库归属（账号/组织）" : "Owner / Org";
        } else if (scope.kind === "single_repo") {
          title = `${scope.values[0]}${extra}`;
          subtitle = zh ? "指定仓库" : "Single repo";
        } else if (scope.kind === "alias_only") {
          title = `${scope.values[0]}${extra}`;
          subtitle = zh ? "仅 SSH 别名" : "Alias only";
        }
      } else if (scope?.kind === "all_host" || scope?.kind === "alias_only") {
        const ep =
          (scope.endpointId ? prof?.endpoints.find((e) => e.id === scope.endpointId) : undefined) ??
          prof?.endpoints[0];
        if (scope.kind === "alias_only") {
          const aliasList =
            ep?.aliases
              .map((a) => a.trim())
              .filter((a) => a && a.toLowerCase() !== ep.hostname.trim().toLowerCase()) ?? [];
          title =
            aliasList.length > 1
              ? `${aliasList[0]} +${aliasList.length - 1}`
              : aliasList[0] || first.pattern;
          subtitle = zh ? "仅 SSH 别名" : "Alias only";
        } else {
          title = ep?.hostname || first.pattern;
          subtitle = zh ? "整站匹配" : "All repos on host";
        }
      } else if (!first.autoGenerated) {
        subtitle =
          first.kind === "gitdir"
            ? zh
              ? "自定义目录规则"
              : "Custom folder rule"
            : zh
              ? "自定义地址规则"
              : "Custom URL rule";
      }

      const anyEnabled = list.some((r) => r.enabled);
      const nodeId = `rule:${bKey}`;
      ruleNodes.push({
        id: nodeId,
        col: 0,
        profileId: first.profileId,
        color: prof?.color ?? first.profileColor,
        kind: first.kind,
        title,
        subtitle,
        orderLabel,
        protocols,
        sortKeys: list.map((r) => r.sortKey || r.condition),
        enabled: anyEnabled,
        isCustom: !first.autoGenerated,
      });

      if (prof) {
        addEdge({
          id: `${nodeId}->profile:${prof.id}`,
          from: nodeId,
          to: `profile:${prof.id}`,
          color: prof.color,
          enabled: anyEnabled && prof.enabled,
          conflict: false,
          ruleSortKeys: list.map((r) => r.sortKey || r.condition),
          profileId: prof.id,
        });
      }
    }

    // Build profiles, endpoints, and deduplicated key+server target nodes
    const sortedProfiles = [...config.profiles].sort((a, b) => Number(b.enabled) - Number(a.enabled));
    for (const prof of sortedProfiles) {
      const pNodeId = `profile:${prof.id}`;
      profileNodes.push({
        id: pNodeId,
        col: 1,
        profileId: prof.id,
        color: prof.color,
        name: prof.name,
        gitUserName: prof.gitUserName,
        gitUserEmail: prof.gitUserEmail,
        enabled: prof.enabled,
        isFallback: prof.id === fallbackProfileId,
        ruleCount: ruleCountByProfile.get(prof.id) ?? 0,
      });

      for (const ep of prof.endpoints) {
        const epNodeId = `ep:${prof.id}:${ep.id}`;
        const aliases = ep.aliases
          .map((a) => a.trim())
          .filter((a) => a.length > 0 && a.toLowerCase() !== ep.hostname.trim().toLowerCase());
        const hasAutoRewrite =
          aliases.length > 0 &&
          prof.scopes.some(
            (s) =>
              s.enabled &&
              s.autoRewriteUrl &&
              (s.endpointId === null || s.endpointId === ep.id),
          );

        let mechanismLabel: string;
        if (prof.routeStrategy === "ssh_command") {
          mechanismLabel = zh ? "强制指定私钥命令" : "Pinned SSH command";
        } else if (hasAutoRewrite) {
          mechanismLabel = zh ? "原链接自动改写为别名" : "Auto-rewrites raw URL";
        } else if (ep.isDefaultHost && aliases.length > 0) {
          mechanismLabel = zh ? "默认入口 / 别名可用" : "Default host & alias";
        } else if (ep.isDefaultHost) {
          mechanismLabel = zh ? "该站默认入口" : "Default host entry";
        } else if (aliases.length > 0) {
          mechanismLabel = zh ? "仅通过别名连接" : "Via SSH alias only";
        } else {
          mechanismLabel = zh ? "跟随默认 SSH 配置" : "System SSH default";
        }

        const epIssues = issues.filter(
          (iss) =>
            iss.profileId === prof.id &&
            iss.endpointId === ep.id &&
            (iss.code === "HOST_CONFLICT_MANAGED" || iss.code === "MULTIPLE_ALL_HOST_SAME_SERVER"),
        );
        const errorIssue = epIssues.find((i) => i.severity === "error");
        const warnIssue = epIssues.find((i) => i.severity === "warning");

        endpointNodes.push({
          id: epNodeId,
          col: 2,
          profileId: prof.id,
          endpointId: ep.id,
          color: prof.color,
          platform: ep.platform,
          hostname: ep.hostname.trim() || "—",
          port: ep.port || 22,
          user: ep.user.trim() || "git",
          isDefaultHost: ep.isDefaultHost,
          aliases,
          mechanismLabel,
          enabled: prof.enabled,
          severity: errorIssue ? "error" : warnIssue ? "warning" : "none",
          issueText: errorIssue
            ? zh
              ? errorIssue.messageZh
              : errorIssue.messageEn
            : warnIssue
              ? zh
                ? warnIssue.messageZh
                : warnIssue.messageEn
              : null,
        });

        addEdge({
          id: `${pNodeId}->${epNodeId}`,
          from: pNodeId,
          to: epNodeId,
          color: prof.color,
          enabled: prof.enabled,
          conflict: Boolean(errorIssue),
          profileId: prof.id,
          endpointId: ep.id,
        });

        const keyPath = ep.keyPath.trim();
        const user = ep.user.trim() || "git";
        const host = ep.hostname.trim() || "—";
        const port = ep.port || 22;
        const serverLabel = port === 22 ? `${user}@${host}` : `${user}@${host}:${port}`;
        const tKey = `${keyPath ? normalizePathKey(keyPath) : `empty::${ep.id}`}::${serverLabel.toLowerCase()}`;
        const tNodeId = `target:${tKey}`;

        let tNode = targetMap.get(tNodeId);
        if (!tNode) {
          const meta = matchKeyMeta(keyPath, keys, ep.keyId);
          tNode = {
            id: tNodeId,
            col: 3,
            keyPath,
            keyFilename: meta?.filename ?? (keyBasename(keyPath) || (zh ? "未配置私钥" : "No key set")),
            matchedKeyId: meta?.id ?? null,
            algorithm: meta ? meta.algorithm.toUpperCase() : null,
            permissionOk: meta ? meta.permissionOk : true,
            hasKey: Boolean(keyPath),
            serverLabel,
            enabled: prof.enabled,
          };
          targetMap.set(tNodeId, tNode);
          targetNodes.push(tNode);
        } else if (prof.enabled) {
          tNode.enabled = true;
        }

        addEdge({
          id: `${epNodeId}->${tNodeId}`,
          from: epNodeId,
          to: tNodeId,
          color: prof.color,
          enabled: prof.enabled,
          conflict: Boolean(errorIssue),
          profileId: prof.id,
          endpointId: ep.id,
        });
      }
    }

    // Align rule cards with their profile's vertical position (preserving #orderIndex inside each profile) to minimize crossed curves
    const profileRank = new Map(sortedProfiles.map((p, i) => [p.id, i]));
    ruleNodes.sort((a, b) => {
      const pa = profileRank.get(a.profileId) ?? Number.MAX_SAFE_INTEGER;
      const pb = profileRank.get(b.profileId) ?? Number.MAX_SAFE_INTEGER;
      return pa - pb;
    });

    return { ruleNodes, profileNodes, endpointNodes, targetNodes, edges };
  }, [config, rules, keys, issues, fallbackProfileId, zh]);

  // Directional focus traversal when hovering or locking a node (avoids jumping sideways across unrelated accounts)
  const focusSets = useMemo(() => {
    const seed = hoveredNodeId ?? lockedNodeId;
    if (!seed) return null;
    const nodeIds = new Set<string>([seed]);
    const edgeIds = new Set<string>();

    const walk = (dir: "forward" | "backward") => {
      const queue = [seed];
      const visited = new Set<string>([seed]);
      while (queue.length > 0) {
        const cur = queue.shift()!;
        for (const e of graph.edges) {
          const match = dir === "forward" ? e.from === cur : e.to === cur;
          if (!match) continue;
          edgeIds.add(e.id);
          const next = dir === "forward" ? e.to : e.from;
          nodeIds.add(next);
          if (!visited.has(next)) {
            visited.add(next);
            queue.push(next);
          }
        }
      }
    };
    walk("forward");
    walk("backward");
    return { nodeIds, edgeIds, seed };
  }, [hoveredNodeId, lockedNodeId, graph.edges]);

  // Trace overlay mapped from testResult
  const traceSets = useMemo(() => {
    if (!testResult) return null;
    const winnerRuleKeys = new Set<string>();
    const overriddenRuleKeys = new Set<string>();
    for (const h of testResult.hits) {
      const k = h.rule.sortKey || h.rule.condition;
      if (h.isWinner) winnerRuleKeys.add(k);
      else overriddenRuleKeys.add(k);
    }

    const winNodeIds = new Set<string>();
    const overriddenNodeIds = new Set<string>();
    const winEdgeIds = new Set<string>();
    const overriddenEdgeIds = new Set<string>();

    const winnerRuleNodeMap = new Map<string, string>();
    for (const rn of graph.ruleNodes) {
      const winKey = rn.sortKeys.find((k) => winnerRuleKeys.has(k));
      if (winKey) {
        winNodeIds.add(rn.id);
        const hit = testResult.hits.find((h) => (h.rule.sortKey || h.rule.condition) === winKey);
        if (hit) winnerRuleNodeMap.set(rn.id, `#${hit.rule.orderIndex + 1}`);
      } else if (rn.sortKeys.some((k) => overriddenRuleKeys.has(k))) {
        overriddenNodeIds.add(rn.id);
      }
    }

    const winnerProfileNodeId = testResult.winnerProfileId
      ? `profile:${testResult.winnerProfileId}`
      : null;
    if (winnerProfileNodeId && graph.profileNodes.some((p) => p.id === winnerProfileNodeId)) {
      winNodeIds.add(winnerProfileNodeId);
    }

    const effEpNode = testResult.effectiveEndpointId
      ? graph.endpointNodes.find((e) => e.endpointId === testResult.effectiveEndpointId) ?? null
      : null;
    const splitMismatch = Boolean(
      winnerProfileNodeId &&
        effEpNode &&
        effEpNode.profileId !== testResult.winnerProfileId &&
        testResult.sshVia !== "https",
    );

    if (effEpNode && !testResult.blockedByStrict && testResult.sshVia !== "https") {
      winNodeIds.add(effEpNode.id);
    }

    for (const e of graph.edges) {
      if (e.from.startsWith("rule:")) {
        if (winNodeIds.has(e.from) && e.to === winnerProfileNodeId) {
          winEdgeIds.add(e.id);
        } else if (overriddenNodeIds.has(e.from)) {
          overriddenEdgeIds.add(e.id);
        }
      } else if (e.from === winnerProfileNodeId && effEpNode && e.to === effEpNode.id) {
        winEdgeIds.add(e.id);
      } else if (effEpNode && e.from === effEpNode.id && !testResult.blockedByStrict && testResult.sshVia !== "https") {
        winEdgeIds.add(e.id);
        winNodeIds.add(e.to);
      }
    }

    return {
      winNodeIds,
      overriddenNodeIds,
      winEdgeIds,
      overriddenEdgeIds,
      winnerRuleNodeMap,
      effEpNode,
      splitMismatch,
    };
  }, [testResult, graph]);

  const measureEdges = useCallback(() => {
    const root = canvasRef.current;
    if (!root) return;
    const base = root.getBoundingClientRect();
    const next: MeasuredEdge[] = [];
    for (const edge of graph.edges) {
      const fromEl = nodeElsRef.current.get(edge.from);
      const toEl = nodeElsRef.current.get(edge.to);
      if (!fromEl || !toEl) continue;
      const fr = fromEl.getBoundingClientRect();
      const tr = toEl.getBoundingClientRect();
      const x1 = fr.right - base.left;
      const y1 = fr.top - base.top + fr.height / 2;
      const x2 = tr.left - base.left;
      const y2 = tr.top - base.top + tr.height / 2;
      const dx = Math.max(24, (x2 - x1) * 0.5);
      next.push({
        edge,
        d: `M ${x1} ${y1} C ${x1 + dx} ${y1}, ${x2 - dx} ${y2}, ${x2} ${y2}`,
        x1,
        y1,
        x2,
        y2,
      });
    }
    const nextWidth = root.scrollWidth;
    const nextHeight = root.scrollHeight;
    setCanvasSize((prev) =>
      prev.width === nextWidth && prev.height === nextHeight
        ? prev
        : { width: nextWidth, height: nextHeight },
    );
    setMeasured(next);
  }, [graph.edges]);

  useLayoutEffect(() => {
    let rafId: number | null = null;
    const scheduleMeasure = () => {
      if (rafId !== null) return;
      rafId = window.requestAnimationFrame(() => {
        rafId = null;
        measureEdges();
      });
    };
    scheduleMeasure();
    const root = canvasRef.current;
    if (!root || typeof ResizeObserver === "undefined") {
      return () => {
        if (rafId !== null) window.cancelAnimationFrame(rafId);
      };
    }
    const ro = new ResizeObserver(scheduleMeasure);
    ro.observe(root);
    return () => {
      ro.disconnect();
      if (rafId !== null) window.cancelAnimationFrame(rafId);
    };
  }, [measureEdges, graph, traceSets, hitsExpanded]);

  useEffect(() => {
    const el = canvasScrollRef.current;
    if (!el) return;
    syncCanvasOverflow();
    const ro = typeof ResizeObserver !== "undefined" ? new ResizeObserver(syncCanvasOverflow) : null;
    ro?.observe(el);
    return () => ro?.disconnect();
  }, [syncCanvasOverflow, graph]);

  const setNodeRef = useCallback((id: string) => {
    let cb = nodeRefCallbacksRef.current.get(id);
    if (!cb) {
      cb = (el: HTMLDivElement | null) => {
        if (el) {
          nodeElsRef.current.set(id, el);
          nodeRefCallbacksRef.current.set(id, cb!);
        } else {
          nodeElsRef.current.delete(id);
          if (nodeRefCallbacksRef.current.get(id) === cb) {
            nodeRefCallbacksRef.current.delete(id);
          }
        }
      };
      nodeRefCallbacksRef.current.set(id, cb);
    }
    return cb;
  }, []);

  const quickSamples: QuickSample[] = useMemo(() => {
    if (isDemo) {
      return demoScenarios.map((s) => ({
        id: s.id,
        label: s.label,
        input: s.input,
        hint: s.hint,
      }));
    }
    return buildLiveSamples(config, rules, zh);
  }, [isDemo, demoScenarios, config, rules, zh]);

  const syncSampleScroll = useCallback(() => {
    const el = samplesScrollRef.current;
    if (!el) {
      setSampleScroll((prev) => (prev.left || prev.right ? { left: false, right: false } : prev));
      return;
    }
    const left = el.scrollLeft > 1;
    const right = el.scrollLeft + el.clientWidth < el.scrollWidth - 1;
    setSampleScroll((prev) => (prev.left === left && prev.right === right ? prev : { left, right }));
  }, []);

  useEffect(() => {
    const el = samplesScrollRef.current;
    if (!el) return;
    el.scrollLeft = 0;
    syncSampleScroll();
    const onWheel = (ev: WheelEvent) => {
      if (el.scrollWidth <= el.clientWidth + 1) return;
      if (Math.abs(ev.deltaY) > Math.abs(ev.deltaX)) {
        ev.preventDefault();
        el.scrollLeft += ev.deltaY;
      }
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    const ro = typeof ResizeObserver !== "undefined" ? new ResizeObserver(syncSampleScroll) : null;
    ro?.observe(el);
    return () => {
      el.removeEventListener("wheel", onWheel);
      ro?.disconnect();
    };
  }, [quickSamples, syncSampleScroll]);

  const scrollSamplesBy = (delta: number) => {
    samplesScrollRef.current?.scrollBy({ left: delta, behavior: "smooth" });
  };

  const hasAnyDimming = Boolean(focusSets || traceSets);

  const getNodeVisualState = (id: string) => {
    if (focusSets) {
      return {
        highlighted: focusSets.nodeIds.has(id),
        dimmed: !focusSets.nodeIds.has(id),
        overridden: Boolean(traceSets?.overriddenNodeIds.has(id)),
        isWinner: Boolean(traceSets?.winNodeIds.has(id)),
        isSeed: focusSets.seed === id,
      };
    }
    if (traceSets) {
      const isWinner = traceSets.winNodeIds.has(id);
      const overridden = traceSets.overriddenNodeIds.has(id);
      return {
        highlighted: isWinner,
        dimmed: !isWinner && !overridden,
        overridden,
        isWinner,
        isSeed: false,
      };
    }
    return {
      highlighted: false,
      dimmed: false,
      overridden: false,
      isWinner: false,
      isSeed: false,
    };
  };

  // Derive plain-Chinese step 4 & 5 descriptions for active trace
  const traceSummary = useMemo(() => {
    if (!testResult) return null;
    const winnerProfile = testResult.winnerProfileId
      ? config.profiles.find((p) => p.id === testResult.winnerProfileId) ?? null
      : null;
    const winnerHit = testResult.hits.find((h) => h.isWinner) ?? null;
    const overriddenCount = testResult.hits.filter((h) => !h.isWinner).length;
    const effEp = testResult.effectiveEndpointId
      ? config.profiles.flatMap((p) => p.endpoints).find((e) => e.id === testResult.effectiveEndpointId) ?? null
      : null;

    let sshTitle = zh ? "未触发 SSH" : "No SSH transport";
    let sshDetail = "—";
    let sshTone: "default" | "info" | "warning" | "danger" = "default";

    if (testResult.blockedByStrict) {
      sshTitle = zh ? "提交已拦截" : "Commit blocked";
      sshDetail =
        testResult.effectiveHostAlias &&
        (testResult.detectedKind === "remote_url" || Boolean(testResult.detectedRemoteUrl))
          ? zh
            ? `直连 SSH 将回落 ${testResult.effectiveHostAlias}`
            : `Raw SSH would hit ${testResult.effectiveHostAlias}`
          : zh
            ? "未分配账号身份"
            : "No identity assigned";
      sshTone = "danger";
    } else if (testResult.sshVia === "alias_rewrite") {
      sshTitle = zh ? "自动改写别名" : "Auto-rewrite alias";
      sshDetail = `${testResult.extractedHost ?? ""} → ${testResult.effectiveHostAlias ?? ""}`;
      sshTone = "info";
    } else if (testResult.sshVia === "alias_direct") {
      sshTitle = zh ? "使用 SSH 别名" : "Direct SSH alias";
      sshDetail = testResult.effectiveHostAlias ?? "—";
      sshTone = "info";
    } else if (testResult.sshVia === "ssh_command") {
      sshTitle = zh ? "强制指定私钥" : "Pinned sshCommand";
      sshDetail = testResult.sshCommandPreview ?? keyBasename(testResult.effectiveKeyPath ?? "");
      sshTone = "info";
    } else if (testResult.sshVia === "default_host") {
      sshTitle = zh ? "走该站默认" : "Default host";
      sshDetail = testResult.effectiveHostAlias ?? testResult.extractedHost ?? "—";
      sshTone = traceSets?.splitMismatch ? "warning" : "default";
    } else if (testResult.sshVia === "https") {
      sshTitle = zh ? "HTTPS 通道" : "HTTPS transport";
      sshDetail = zh ? "不使用 SSH 密钥" : "Uses Git HTTPS creds";
    } else if (testResult.sshVia === "config_only") {
      sshTitle = zh ? "按仓库远程地址决定" : "Depends on repo remote";
      sshDetail = effEp
        ? effEp.isDefaultHost
          ? zh
            ? `通常走 ${effEp.hostname}（该站默认）`
            : `Usually ${effEp.hostname} (default)`
          : effEp.aliases[0]
            ? zh
              ? `对应别名 ${effEp.aliases[0]}`
              : `Alias ${effEp.aliases[0]}`
            : effEp.hostname
        : "—";
    } else if (testResult.sshVia === "system_ssh") {
      sshTitle = zh ? "外部 SSH 配置" : "Unmanaged SSH";
      sshDetail = testResult.effectiveHostAlias ?? "—";
      sshTone = "warning";
    }

    const rawKey =
      testResult.effectiveKeyPath ?? testResult.sshResolved?.identityFiles[0] ?? "";
    const keyLabel =
      testResult.blockedByStrict || testResult.sshVia === "https"
        ? "—"
        : keyBasename(rawKey) || (zh ? "系统默认密钥" : "System default key");
    const targetHost =
      testResult.sshResolved?.hostname ?? effEp?.hostname ?? testResult.extractedHost ?? "";
    const targetPort = testResult.sshResolved?.port ?? effEp?.port ?? 22;
    const targetUser = testResult.sshResolved?.user ?? effEp?.user ?? "git";
    const targetServer =
      testResult.blockedByStrict || testResult.sshVia === "https" || !targetHost
        ? "—"
        : targetPort === 22
          ? `${targetUser}@${targetHost}`
          : `${targetUser}@${targetHost}:${targetPort}`;

    return {
      winnerProfile,
      winnerHit,
      overriddenCount,
      sshTitle,
      sshDetail,
      sshTone,
      keyLabel,
      rawKey,
      targetServer,
    };
  }, [testResult, config.profiles, traceSets?.splitMismatch, zh]);

  const columns = [
    { num: "1", title: zh ? "匹配入口" : "Match Rules", count: graph.ruleNodes.length },
    { num: "2", title: zh ? "账号档案" : "Profiles", count: graph.profileNodes.length },
    { num: "3", title: zh ? "SSH 入口" : "SSH Entry", count: graph.endpointNodes.length },
    { num: "4", title: zh ? "私钥与服务器" : "Key & Server", count: graph.targetNodes.length },
  ];

  // Sort edges so inactive lines stay underneath active highlighted / flow curves
  const orderedMeasured = useMemo(() => {
    const rank = (e: FlowEdge) => {
      if (focusSets?.edgeIds.has(e.id)) return 3;
      if (!focusSets && traceSets?.winEdgeIds.has(e.id)) return 3;
      if (traceSets?.overriddenEdgeIds.has(e.id)) return 2;
      if (e.conflict) return 1;
      return 0;
    };
    return [...measured].sort((a, b) => rank(a.edge) - rank(b.edge));
  }, [measured, focusSets, traceSets]);

  if (graph.profileNodes.length === 0) {
    return (
      <Card className="empty-grid px-6 py-16 text-center space-y-3">
        <div className="mx-auto flex h-10 w-10 items-center justify-center rounded-[10px] border border-border bg-card surface-control">
          <Sparkles className="h-4.5 w-4.5 text-muted-foreground" />
        </div>
        <p className="text-[12.5px] text-muted-foreground">
          {zh
            ? "还没有可绘制的账号链路，可以先打开双 GitHub 示例看看分流原理。"
            : "No profiles yet. Open the Dual-GitHub demo to preview how routing works."}
        </p>
        <div>
          <Button variant="outline" size="sm" onClick={() => onToggleDemo(true)}>
            <Sparkles className="h-3.5 w-3.5" />
            {zh ? "查看双 GitHub 示例" : "Open Dual-GitHub Demo"}
          </Button>
        </div>
      </Card>
    );
  }

  return (
    <Card className="overflow-hidden">
      {/* Compact docked trace bar + scenario pills */}
      <div className="border-b border-border/70 bg-muted/20 px-5 py-3.5 space-y-2.5">
        <div className="flex gap-2">
          <div className="relative min-w-0 flex-1">
            <Search className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 h-3.5 w-3.5 text-muted-foreground" />
            <Input
              className="pl-8 pr-7 font-mono text-[12px] bg-card"
              value={testInput}
              onChange={(e) => onInputChange(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") onRunSample();
                if (e.key === "Escape") onClearTest();
              }}
              placeholder={placeholder}
            />
            {(testInput || testResult) && (
              <button
                type="button"
                aria-label={zh ? "清空" : "Clear"}
                onClick={onClearTest}
                className="absolute right-1.5 top-1/2 -translate-y-1/2 rounded p-0.5 text-muted-foreground/70 hover:bg-muted hover:text-foreground cursor-pointer"
              >
                <X className="h-3 w-3" />
              </button>
            )}
          </div>
          {!isDemo && (
            <Button
              variant="outline"
              onClick={onPickDir}
              aria-label={pickDirLabel}
              title={pickDirLabel}
            >
              <FolderOpen className="h-3.5 w-3.5" />
            </Button>
          )}
          <Button disabled={testing || !testInput.trim()} onClick={() => onRunSample()}>
            {testing ? (zh ? "追踪中..." : "Tracing...") : zh ? "追踪链路" : "Trace"}
          </Button>
        </div>

        {quickSamples.length > 0 && (
          <div className="flex items-center gap-1 min-w-0">
            {sampleScroll.left && (
              <button
                type="button"
                aria-label={zh ? "向左滚动示例" : "Scroll samples left"}
                onClick={() => scrollSamplesBy(-240)}
                className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full border border-border bg-card text-muted-foreground hover:text-foreground hover:border-foreground/25 transition-colors cursor-pointer"
              >
                <ChevronLeft className="h-3.5 w-3.5" />
              </button>
            )}
            <div
              ref={samplesScrollRef}
              onScroll={syncSampleScroll}
              className="flex flex-1 min-w-0 items-center gap-1.5 overflow-x-auto [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
            >
              {quickSamples.map((s) => {
                const active =
                  testResult?.input.trim().toLowerCase() === s.input.trim().toLowerCase();
                return (
                  <button
                    key={s.id}
                    type="button"
                    title={s.hint ? `${s.hint}\n${s.input}` : `${s.label} · ${s.input}`}
                    onClick={() => onRunSample(s.input)}
                    className={cn(
                      "inline-flex shrink-0 items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[11px] transition-colors cursor-pointer max-w-[260px] xl:max-w-[340px]",
                      active
                        ? "border-accent-brand/60 bg-accent-brand/10 text-accent-brand font-medium"
                        : "border-border/80 bg-card/80 text-muted-foreground hover:text-foreground hover:border-foreground/25",
                    )}
                  >
                    {s.color && (
                      <span
                        className="h-1.5 w-1.5 rounded-full shrink-0"
                        style={{ backgroundColor: s.color }}
                      />
                    )}
                    <span className="truncate">{s.label}</span>
                    {!isDemo && (
                      <span className="font-mono text-[10px] opacity-65 truncate max-w-[130px] xl:max-w-[200px]">
                        {s.input}
                      </span>
                    )}
                  </button>
                );
              })}
            </div>
            {sampleScroll.right && (
              <button
                type="button"
                aria-label={zh ? "向右滚动示例" : "Scroll samples right"}
                onClick={() => scrollSamplesBy(240)}
                className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full border border-border bg-card text-muted-foreground hover:text-foreground hover:border-foreground/25 transition-colors cursor-pointer"
              >
                <ChevronRight className="h-3.5 w-3.5" />
              </button>
            )}
          </div>
        )}
      </div>

      {/* Single-line natural trace summary strip (zero clipped micro-boxes) */}
      {testResult && traceSummary && (
        <div
          className={cn(
            "border-b border-border/70 px-5 py-2.5 space-y-2 text-[12px] animate-fade-in",
            testResult.blockedByStrict ? "bg-red-500/[0.04]" : "bg-card",
          )}
        >
          <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1.5">
            <div className="flex flex-wrap items-center gap-x-2 gap-y-1 min-w-0">
              {testResult.blockedByStrict ? (
                <>
                  <ShieldAlert className="h-3.5 w-3.5 text-red-600 dark:text-red-400 shrink-0" />
                  <span className="font-medium text-red-600 dark:text-red-400">
                    {zh ? "无匹配规则，严格模式已拦截提交" : "No matching rule — commit blocked"}
                  </span>
                  {testResult.effectiveHostAlias &&
                    (testResult.detectedKind === "remote_url" ||
                      Boolean(testResult.detectedRemoteUrl)) && (
                    <span className="text-[11px] text-muted-foreground">
                      {zh
                        ? `（若直接走 SSH 会回落到 ${testResult.effectiveHostAlias} 的默认私钥）`
                        : `(raw SSH would fall back to ${testResult.effectiveHostAlias})`}
                    </span>
                  )}
                </>
              ) : (
                <>
                  <CheckCircle2 className="h-3.5 w-3.5 text-emerald-600 dark:text-emerald-400 shrink-0" />
                  {traceSummary.winnerHit ? (
                    <span className="inline-flex items-center gap-1 text-foreground">
                      <span className="text-muted-foreground">{zh ? "命中" : "Matched"}</span>
                      <code className="rounded bg-muted px-1.5 py-[1px] font-mono text-[11px]">
                        #{traceSummary.winnerHit.rule.orderIndex + 1}
                      </code>
                      {traceSummary.overriddenCount > 0 && (
                        <button
                          type="button"
                          onClick={() => setHitsExpanded((v) => !v)}
                          className="inline-flex items-center gap-0.5 text-[11px] font-medium text-amber-700 dark:text-amber-400 hover:underline cursor-pointer"
                        >
                          {zh
                            ? `覆盖前 ${traceSummary.overriddenCount} 条`
                            : `overrides ${traceSummary.overriddenCount}`}
                          {hitsExpanded ? (
                            <ChevronUp className="h-3 w-3" />
                          ) : (
                            <ChevronDown className="h-3 w-3" />
                          )}
                        </button>
                      )}
                    </span>
                  ) : testResult.fallbackUsed ? (
                    <span className="text-amber-700 dark:text-amber-400 font-medium">
                      {zh ? "未命中，走兜底" : "Fallback profile"}
                    </span>
                  ) : (
                    <span className="text-muted-foreground">{zh ? "未命中规则" : "No rule hit"}</span>
                  )}

                  {traceSummary.winnerProfile && (
                    <>
                      <ArrowRight className="h-3 w-3 text-muted-foreground/55 shrink-0" />
                      <span className="inline-flex items-center gap-1.5 font-medium">
                        <span
                          className="h-2 w-2 rounded-full shrink-0"
                          style={{ backgroundColor: traceSummary.winnerProfile.color }}
                        />
                        <span>{traceSummary.winnerProfile.name}</span>
                        {testResult.winnerEmail && (
                          <span className="font-mono text-[11px] font-normal text-muted-foreground">
                            {testResult.winnerEmail}
                          </span>
                        )}
                      </span>
                    </>
                  )}

                  <ArrowRight className="h-3 w-3 text-muted-foreground/55 shrink-0" />
                  <span className="inline-flex items-center gap-1.5">
                    <span className="text-muted-foreground">{traceSummary.sshTitle}</span>
                    {traceSummary.sshDetail !== "—" && (
                      <code
                        className="rounded bg-muted px-1.5 py-[1px] font-mono text-[11px]"
                        title={testResult.rewrittenUrl ?? traceSummary.sshDetail}
                      >
                        {traceSummary.sshDetail}
                      </code>
                    )}
                  </span>

                  {traceSummary.keyLabel !== "—" && (
                    <>
                      <ArrowRight className="h-3 w-3 text-muted-foreground/55 shrink-0" />
                      <code
                        className="font-mono text-[11px] text-foreground/90"
                        title={traceSummary.rawKey || traceSummary.keyLabel}
                      >
                        {traceSummary.keyLabel}
                      </code>
                    </>
                  )}
                </>
              )}
            </div>

            <button
              type="button"
              onClick={onClearTest}
              className="inline-flex items-center gap-1 text-[11px] text-muted-foreground hover:text-foreground transition-colors cursor-pointer shrink-0"
            >
              <RotateCcw className="h-3 w-3" />
              {zh ? "返回全景" : "Full map"}
            </button>
          </div>

          {autoSlashedUrl && (
            <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-muted-foreground">
              <span>
                {zh ? "已自动补全尾斜杠，按此地址模拟匹配：" : "Auto-appended trailing slash:"}
              </span>
              <code className="rounded bg-muted px-1.5 py-[0.5px] font-mono text-[10.5px] text-foreground/85 break-all">
                {autoSlashedUrl}
              </code>
            </div>
          )}

          {testResult.detectedRemoteUrl && (
            <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-muted-foreground">
              <span>{zh ? "已联合读取仓库远程地址：" : "Matched with repository remote:"}</span>
              <code className="rounded bg-muted px-1.5 py-[0.5px] font-mono text-[10.5px] text-foreground/85 break-all">
                {testResult.detectedRemoteUrl}
              </code>
            </div>
          )}

          {traceSets?.splitMismatch && traceSets.effEpNode && traceSummary.winnerProfile && (
            <div className="flex items-start gap-2 rounded-md border border-amber-500/30 bg-amber-500/10 px-3 py-1.5 text-[11.5px] text-amber-800 dark:text-amber-300">
              <AlertTriangle className="h-3.5 w-3.5 shrink-0 mt-0.5" />
              <span>
                {zh
                  ? `注意：Git 提交身份命中「${traceSummary.winnerProfile.name}」，但当前链接的 SSH 仍会连向 ${traceSets.effEpNode.hostname} 的默认账号私钥。建议开启「自动改写原链接到别名」或改用 SSH 别名地址。`
                  : `Git identity matched "${traceSummary.winnerProfile.name}", but SSH still routes to the default host key on ${traceSets.effEpNode.hostname}. Enable automatic alias rewrite or use the SSH alias URL.`}
              </span>
            </div>
          )}

          {hitsExpanded && testResult.hits.length > 1 && (
            <div className="rounded-md border border-border/70 bg-muted/25 px-3 py-2 space-y-1 text-[11px]">
              <div className="text-muted-foreground font-medium">
                {zh ? "命中顺序（从上到下加载，最后一条生效）：" : "Match order (last rule wins):"}
              </div>
              {testResult.hits.map((h) => (
                <div
                  key={`${h.rule.sortKey}::${h.rule.orderIndex}`}
                  className="flex items-center justify-between gap-2 min-w-0"
                >
                  <div className="flex items-center gap-1.5 min-w-0">
                    <span className="font-mono text-[10.5px] text-muted-foreground w-6 shrink-0">
                      #{h.rule.orderIndex + 1}
                    </span>
                    <span
                      className="h-2 w-2 rounded-full shrink-0"
                      style={{ backgroundColor: h.rule.profileColor }}
                    />
                    <span className="font-mono truncate">{h.rule.pattern}</span>
                    <span className="text-muted-foreground shrink-0">→ {h.rule.profileName}</span>
                  </div>
                  <Badge variant={h.isWinner ? "success" : "warning"}>
                    {h.isWinner ? (zh ? "生效" : "Winner") : zh ? "被覆盖" : "Overridden"}
                  </Badge>
                </div>
              ))}
            </div>
          )}
        </div>
      )}

      {/* Breathable 4-column panoramic topology canvas */}
      <div className="relative">
      <div
        ref={canvasScrollRef}
        onScroll={syncCanvasOverflow}
        className="table-scroll-x overflow-x-auto px-6 py-6"
        onClick={(e) => {
          if (e.target === e.currentTarget) setLockedNodeId(null);
        }}
      >
        <div
          ref={canvasRef}
          className="relative min-w-[780px]"
          onClick={(e) => {
            if (e.target === e.currentTarget) setLockedNodeId(null);
          }}
        >
          {/* Column headers */}
          <div className="grid grid-cols-[minmax(175px,1.18fr)_minmax(160px,1fr)_minmax(172px,1.08fr)_minmax(178px,1.12fr)] gap-11 lg:gap-14 xl:gap-20 mb-4">
            {columns.map((c) => (
              <div
                key={c.num}
                className="flex items-center justify-between text-[11px] font-medium text-muted-foreground px-0.5"
              >
                <span className="flex items-center gap-1.5">
                  <span className="inline-flex h-4 w-4 items-center justify-center rounded-full bg-muted font-mono text-[10px] text-foreground/80">
                    {c.num}
                  </span>
                  <span>{c.title}</span>
                </span>
                <span className="font-mono text-[10.5px] tabular-nums opacity-70">{c.count}</span>
              </div>
            ))}
          </div>

          {/* SVG connection curves behind node cards */}
          <svg
            aria-hidden="true"
            width={canvasSize.width}
            height={canvasSize.height}
            className="pointer-events-none absolute inset-0 overflow-visible"
          >
            {orderedMeasured.map(({ edge, d, x1, y1, x2, y2 }) => {
              const isFocusActive = focusSets?.edgeIds.has(edge.id) ?? false;
              const isTraceWin = !focusSets && (traceSets?.winEdgeIds.has(edge.id) ?? false);
              const isTraceOverridden =
                !focusSets && (traceSets?.overriddenEdgeIds.has(edge.id) ?? false);

              let stroke = edge.color;
              let strokeWidth = 1.5;
              let opacity = edge.enabled ? 0.36 : 0.16;
              let dash: string | undefined = edge.enabled ? undefined : "3 3";
              let flowClass = "";

              if (edge.conflict) {
                stroke = "#ef4444";
                strokeWidth = 1.75;
                opacity = hasAnyDimming && !isFocusActive && !isTraceWin ? 0.3 : 0.82;
                dash = "4 3";
              }

              if (isFocusActive) {
                strokeWidth = 2.25;
                opacity = 0.92;
              } else if (isTraceWin) {
                strokeWidth = 2.4;
                opacity = 0.95;
                dash = undefined;
                flowClass = "flow-edge-active";
              } else if (isTraceOverridden) {
                stroke = "#f59e0b";
                strokeWidth = 1.85;
                opacity = 0.85;
                dash = "4 4";
              } else if (hasAnyDimming) {
                opacity = 0.18;
              }

              const showDots = isFocusActive || isTraceWin;
              return (
                <g key={edge.id}>
                  {isTraceWin && (
                    <path
                      d={d}
                      fill="none"
                      stroke={stroke}
                      strokeWidth={2.4}
                      strokeOpacity={0.22}
                      strokeLinecap="round"
                    />
                  )}
                  <path
                    d={d}
                    fill="none"
                    stroke={stroke}
                    strokeWidth={strokeWidth}
                    strokeOpacity={opacity}
                    strokeDasharray={dash}
                    strokeLinecap="round"
                    className={cn("transition-opacity duration-150", flowClass)}
                  />
                  {showDots && (
                    <>
                      <circle cx={x1} cy={y1} r={2.5} fill={stroke} fillOpacity={0.95} />
                      <circle cx={x2} cy={y2} r={2.5} fill={stroke} fillOpacity={0.95} />
                    </>
                  )}
                </g>
              );
            })}
          </svg>

          {/* 4 node columns */}
          <div className="relative z-10 grid grid-cols-[minmax(175px,1.18fr)_minmax(160px,1fr)_minmax(172px,1.08fr)_minmax(178px,1.12fr)] gap-11 lg:gap-14 xl:gap-20 items-stretch">
            {/* Column 1: Rules */}
            <div className="flex flex-col justify-center gap-3">
              {graph.ruleNodes.length === 0 ? (
                <div className="rounded-[9px] border border-dashed border-border px-3.5 py-5 text-center text-[11px] text-muted-foreground">
                  {zh ? "暂无匹配规则" : "No rules"}
                </div>
              ) : (
                graph.ruleNodes.map((node) => {
                  const st = getNodeVisualState(node.id);
                  const winOrder = traceSets?.winnerRuleNodeMap.get(node.id);
                  return (
                    <div
                      key={node.id}
                      ref={setNodeRef(node.id)}
                      role="button"
                      tabIndex={0}
                      onMouseEnter={() => setHoveredNodeId(node.id)}
                      onMouseLeave={() => setHoveredNodeId(null)}
                      onFocus={() => setHoveredNodeId(node.id)}
                      onBlur={() => setHoveredNodeId(null)}
                      onClick={() => setLockedNodeId((cur) => (cur === node.id ? null : node.id))}
                      onKeyDown={(e) => {
                        if (e.target !== e.currentTarget) return;
                        if (e.key === "Enter" || e.key === " ") {
                          e.preventDefault();
                          setLockedNodeId((cur) => (cur === node.id ? null : node.id));
                        }
                      }}
                      style={st.highlighted ? { borderColor: node.color } : undefined}
                      className={cn(
                        "rounded-[9px] border border-border bg-card px-3.5 py-2.5 text-left transition-all duration-150 cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring",
                        !node.enabled && !st.highlighted && "opacity-45 border-dashed",
                        st.overridden && !st.highlighted && "border-amber-500/60 bg-amber-500/[0.04]",
                        st.highlighted && "shadow-sm",
                        st.isSeed && "ring-2 ring-primary/25",
                        st.dimmed && "opacity-45 hover:opacity-85",
                      )}
                    >
                      <div className="flex items-center justify-between gap-2 text-[10.5px] text-muted-foreground">
                        <span className="inline-flex items-center gap-1 min-w-0">
                          {node.kind === "gitdir" ? (
                            <Folder className="h-3 w-3 shrink-0" />
                          ) : (
                            <Globe className="h-3 w-3 shrink-0" />
                          )}
                          <span className="truncate">{node.subtitle}</span>
                        </span>
                        <span
                          className="font-mono text-[10px] shrink-0"
                          title={
                            node.sortKeys.length > 1
                              ? zh
                                ? `对应列表顺序 ${node.orderLabel}`
                                : `List order ${node.orderLabel}`
                              : undefined
                          }
                        >
                          {winOrder ??
                            (node.sortKeys.length > 1
                              ? zh
                                ? `${node.sortKeys.length} 条规则`
                                : `${node.sortKeys.length} rules`
                              : node.orderLabel)}
                        </span>
                      </div>
                      <div
                        className="mt-1 font-mono text-[11.5px] font-medium truncate"
                        title={node.title}
                      >
                        {node.title}
                      </div>
                      {(node.protocols.length > 0 || st.isWinner || st.overridden || !node.enabled) && (
                        <div className="mt-1.5 flex flex-wrap items-center gap-1">
                          {node.protocols.map((p) => (
                            <span
                              key={p}
                              className="rounded border border-border/80 bg-muted/40 px-1 py-[0.5px] font-mono text-[9.5px] text-muted-foreground"
                            >
                              {formatProtocol(p)}
                            </span>
                          ))}
                          {st.isWinner && (
                            <Badge variant="success">{zh ? "胜出" : "Hit"}</Badge>
                          )}
                          {st.overridden && !st.isWinner && (
                            <Badge variant="warning">{zh ? "被覆盖" : "Overridden"}</Badge>
                          )}
                          {!node.enabled && (
                            <Badge variant="outline">{zh ? "停用" : "Off"}</Badge>
                          )}
                        </div>
                      )}
                    </div>
                  );
                })
              )}
            </div>

            {/* Column 2: Profiles */}
            <div className="flex flex-col justify-center gap-5">
              {graph.profileNodes.map((node) => {
                const st = getNodeVisualState(node.id);
                return (
                  <div
                    key={node.id}
                    ref={setNodeRef(node.id)}
                    role="button"
                    tabIndex={0}
                    onMouseEnter={() => setHoveredNodeId(node.id)}
                    onMouseLeave={() => setHoveredNodeId(null)}
                    onFocus={() => setHoveredNodeId(node.id)}
                    onBlur={() => setHoveredNodeId(null)}
                    onClick={() => setLockedNodeId((cur) => (cur === node.id ? null : node.id))}
                    onKeyDown={(e) => {
                      if (e.target !== e.currentTarget) return;
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        setLockedNodeId((cur) => (cur === node.id ? null : node.id));
                      }
                    }}
                    style={st.highlighted ? { borderColor: node.color } : undefined}
                    className={cn(
                      "group rounded-[9px] border border-border bg-card px-3.5 py-3 transition-all duration-150 cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring",
                      !node.enabled && !st.highlighted && "opacity-45 border-dashed",
                      st.highlighted && "shadow-sm",
                      st.isSeed && "ring-2 ring-primary/25",
                      st.dimmed && "opacity-45 hover:opacity-85",
                    )}
                  >
                    <div className="flex items-center justify-between gap-1.5">
                      <div className="flex items-center gap-1.5 min-w-0">
                        <span
                          className="h-2.5 w-2.5 rounded-full shrink-0"
                          style={{ backgroundColor: node.color }}
                        />
                        <span className="text-[12px] font-semibold truncate">{node.name}</span>
                      </div>
                      {!isDemo && (
                        <button
                          type="button"
                          aria-label={zh ? `前往账号 ${node.name}` : `Open ${node.name}`}
                          title={zh ? "在账号档案中查看" : "View in Profiles"}
                          onClick={(e) => {
                            e.stopPropagation();
                            onOpenProfile(node.profileId);
                          }}
                          className="rounded p-0.5 text-muted-foreground/70 opacity-45 group-hover:opacity-100 group-focus-within:opacity-100 focus-visible:opacity-100 hover:bg-muted hover:text-foreground transition-opacity cursor-pointer shrink-0"
                        >
                          <ArrowUpRight className="h-3 w-3" />
                        </button>
                      )}
                    </div>
                    <div className="mt-1.5 flex items-center gap-1 text-[10.5px] text-muted-foreground min-w-0">
                      <UserCheck className="h-3 w-3 shrink-0 opacity-70" />
                      <span className="truncate">{node.gitUserName || "—"}</span>
                    </div>
                    <div
                      className="mt-0.5 font-mono text-[10.5px] text-muted-foreground truncate"
                      title={node.gitUserEmail}
                    >
                      {node.gitUserEmail || "—"}
                    </div>
                    {(node.isFallback || !node.enabled || node.ruleCount === 0) && (
                      <div className="mt-2 flex flex-wrap gap-1">
                        {node.isFallback && (
                          <Badge variant="warning">{zh ? "兜底" : "Fallback"}</Badge>
                        )}
                        {!node.enabled && (
                          <Badge variant="outline">{zh ? "已停用" : "Disabled"}</Badge>
                        )}
                        {node.ruleCount === 0 && node.enabled && (
                          <Badge variant="outline">{zh ? "无自动规则" : "No rules"}</Badge>
                        )}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>

            {/* Column 3: SSH Endpoints */}
            <div className="flex flex-col justify-center gap-5">
              {graph.endpointNodes.map((node) => {
                const st = getNodeVisualState(node.id);
                const isRewrittenTarget =
                  testResult?.sshVia === "alias_rewrite" &&
                  testResult.effectiveEndpointId === node.endpointId;
                return (
                  <div
                    key={node.id}
                    ref={setNodeRef(node.id)}
                    role="button"
                    tabIndex={0}
                    title={node.issueText ?? undefined}
                    onMouseEnter={() => setHoveredNodeId(node.id)}
                    onMouseLeave={() => setHoveredNodeId(null)}
                    onFocus={() => setHoveredNodeId(node.id)}
                    onBlur={() => setHoveredNodeId(null)}
                    onClick={() => setLockedNodeId((cur) => (cur === node.id ? null : node.id))}
                    onKeyDown={(e) => {
                      if (e.target !== e.currentTarget) return;
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        setLockedNodeId((cur) => (cur === node.id ? null : node.id));
                      }
                    }}
                    style={
                      st.highlighted && node.severity !== "error"
                        ? { borderColor: node.color }
                        : undefined
                    }
                    className={cn(
                      "rounded-[9px] border border-border bg-card px-3.5 py-3 transition-all duration-150 cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring",
                      !node.enabled && !st.highlighted && "opacity-45 border-dashed",
                      node.severity === "error" && "border-red-500/60 bg-red-500/[0.04]",
                      node.severity === "warning" && !st.highlighted && "border-amber-500/50",
                      st.highlighted && "shadow-sm",
                      st.isSeed && "ring-2 ring-primary/25",
                      st.dimmed && "opacity-45 hover:opacity-85",
                    )}
                  >
                    <div className="flex items-center gap-1.5 min-w-0">
                      <PlatformIcon platform={node.platform} className="h-3.5 w-3.5 shrink-0" />
                      <span className="font-mono text-[11.5px] font-medium truncate">
                        {node.port === 22 ? node.hostname : `${node.hostname}:${node.port}`}
                      </span>
                    </div>
                    <div className="mt-1.5 flex flex-wrap items-center gap-1">
                      {node.isDefaultHost && (
                        <Badge variant="info">{zh ? "该站默认" : "Default"}</Badge>
                      )}
                      {node.aliases.slice(0, 2).map((alias) => (
                        <span
                          key={alias}
                          className="rounded border border-border bg-muted/50 px-1.5 py-[0.5px] font-mono text-[10px] text-foreground/85 truncate max-w-[140px]"
                          title={alias}
                        >
                          {alias}
                        </span>
                      ))}
                      {node.aliases.length > 2 && (
                        <span className="text-[10px] text-muted-foreground font-mono">
                          +{node.aliases.length - 2}
                        </span>
                      )}
                      {node.severity === "error" && (
                        <Badge variant="destructive">{zh ? "冲突" : "Conflict"}</Badge>
                      )}
                    </div>
                    <div className="mt-1.5 text-[10.5px] text-muted-foreground truncate">
                      {isRewrittenTarget
                        ? `${testResult.extractedHost ?? node.hostname} → ${testResult.effectiveHostAlias}`
                        : node.mechanismLabel}
                    </div>
                  </div>
                );
              })}
            </div>

            {/* Column 4: Private key & target server */}
            <div className="flex flex-col justify-center gap-5">
              {graph.targetNodes.map((node) => {
                const st = getNodeVisualState(node.id);
                return (
                  <div
                    key={node.id}
                    ref={setNodeRef(node.id)}
                    role="button"
                    tabIndex={0}
                    onMouseEnter={() => setHoveredNodeId(node.id)}
                    onMouseLeave={() => setHoveredNodeId(null)}
                    onFocus={() => setHoveredNodeId(node.id)}
                    onBlur={() => setHoveredNodeId(null)}
                    onClick={() => setLockedNodeId((cur) => (cur === node.id ? null : node.id))}
                    onKeyDown={(e) => {
                      if (e.target !== e.currentTarget) return;
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        setLockedNodeId((cur) => (cur === node.id ? null : node.id));
                      }
                    }}
                    className={cn(
                      "group rounded-[9px] border border-border bg-card px-3.5 py-3 transition-all duration-150 cursor-pointer outline-none focus-visible:ring-2 focus-visible:ring-ring",
                      !node.enabled && !st.highlighted && "opacity-45 border-dashed",
                      (!node.hasKey || !node.permissionOk) && "border-amber-500/50",
                      st.highlighted && "border-foreground/50 dark:border-primary shadow-sm",
                      st.isSeed && "ring-2 ring-primary/25",
                      st.dimmed && "opacity-45 hover:opacity-85",
                    )}
                  >
                    <div className="flex items-center justify-between gap-1.5">
                      <div className="flex items-center gap-1.5 min-w-0">
                        <KeyRound className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                        <span
                          className={cn(
                            "font-mono text-[11px] font-medium truncate",
                            !node.hasKey && "text-amber-700 dark:text-amber-400",
                          )}
                          title={node.keyPath || node.keyFilename}
                        >
                          {node.keyFilename}
                        </span>
                      </div>
                      {!isDemo && node.matchedKeyId && (
                        <button
                          type="button"
                          aria-label={zh ? `前往密钥 ${node.keyFilename}` : `Open ${node.keyFilename}`}
                          title={zh ? "在 SSH 密钥中查看" : "View in SSH Keys"}
                          onClick={(e) => {
                            e.stopPropagation();
                            onOpenKey(node.matchedKeyId!);
                          }}
                          className="rounded p-0.5 text-muted-foreground/70 opacity-45 group-hover:opacity-100 group-focus-within:opacity-100 focus-visible:opacity-100 hover:bg-muted hover:text-foreground transition-opacity cursor-pointer shrink-0"
                        >
                          <ArrowUpRight className="h-3 w-3" />
                        </button>
                      )}
                    </div>
                    <div
                      className="mt-1.5 font-mono text-[10.5px] text-muted-foreground truncate"
                      title={node.serverLabel}
                    >
                      {node.serverLabel}
                    </div>
                    {(node.algorithm || !node.permissionOk) && (
                      <div className="mt-1.5 flex items-center gap-1.5 text-[10px] text-muted-foreground">
                        {node.algorithm && (
                          <span className="font-mono">{node.algorithm}</span>
                        )}
                        {!node.permissionOk && (
                          <Badge variant="warning">{zh ? "权限异常" : "Unsafe perm"}</Badge>
                        )}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          </div>
        </div>
      </div>
      {canvasOverflowRight && (
        <div
          aria-hidden="true"
          className="pointer-events-none absolute inset-y-0 right-0 flex w-10 items-center justify-end bg-gradient-to-l from-card via-card/75 to-transparent pr-1.5"
        >
          <span className="inline-flex h-5 w-5 items-center justify-center rounded-full border border-border/80 bg-card/90 text-muted-foreground shadow-xs">
            <ChevronRight className="h-3 w-3" />
          </span>
        </div>
      )}
      </div>

      {/* Quiet legend footer */}
      <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1.5 border-t border-border/70 bg-muted/15 px-5 py-2.5 text-[10.5px] text-muted-foreground">
        <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
          <span className="inline-flex items-center gap-1.5">
            <span className="h-[2px] w-4 rounded-full bg-foreground/45" />
            {zh ? "路由关联" : "Route link"}
          </span>
          <span className="inline-flex items-center gap-1.5">
            <span className="h-[2px] w-4 border-t-2 border-dashed border-accent-brand" />
            {zh ? "当前命中" : "Active trace"}
          </span>
          <span className="inline-flex items-center gap-1.5">
            <span className="h-[2px] w-4 border-t-2 border-dashed border-amber-500" />
            {zh ? "被后规则覆盖" : "Overridden"}
          </span>
          <span className="inline-flex items-center gap-1.5">
            <span className="h-[2px] w-4 border-t-2 border-dashed border-red-500" />
            {zh ? "冲突" : "Conflict"}
          </span>
        </div>
        {lockedNodeId ? (
          <button
            type="button"
            onClick={() => setLockedNodeId(null)}
            className="inline-flex items-center gap-1 text-foreground/80 hover:text-foreground cursor-pointer"
          >
            <Lock className="h-3 w-3" />
            {zh ? "取消锁定" : "Unlock"}
            <X className="h-3 w-3" />
          </button>
        ) : (
          <span>
            {isDemo
              ? zh
                ? "虚拟演示数据 · 不影响本地配置"
                : "Read-only demo · local configs untouched"
              : zh
                ? "悬停预览链路 · 点击节点锁定"
                : "Hover to trace · click to pin"}
          </span>
        )}
      </div>
    </Card>
  );
}
