import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  ArrowDown,
  ArrowLeftRight,
  ArrowUp,
  CheckCircle2,
  FolderOpen,
  GitBranch,
  GripVertical,
  List,
  Plus,
  RotateCcw,
  Search,
  Sparkles,
  Trash2,
  X,
  XCircle,
} from "lucide-react";
import {
  Badge,
  Button,
  Card,
  InfoTip,
  Input,
  Label,
  Modal,
  SegmentedControl,
  Select,
  Switch,
} from "@/components/ui";
import { api } from "@/lib/ipc";
import { cn, normalizeGitdirPath, parseBackendError, pickDirectory, uid } from "@/lib/utils";
import { useAppStore, useI18n } from "@/stores/appStore";
import type { GitIncludeRule, RouteTestResult, RuleKind } from "@/types/models";
import { buildDualGithubDemo, evaluateDemoRoute } from "./demoTopology";
import { RouteFlowView } from "./RouteFlowView";

const DRAG_EASE = "cubic-bezier(0.22, 1, 0.36, 1)";
const SIBLING_SHIFT_MS = 220;
const DROP_SETTLE_MS = 190;

function findScrollParent(el: HTMLElement | null): HTMLElement | null {
  let cur = el?.parentElement ?? null;
  while (cur) {
    const overflowY = getComputedStyle(cur).overflowY;
    if ((overflowY === "auto" || overflowY === "scroll") && cur.scrollHeight > cur.clientHeight) {
      return cur;
    }
    cur = cur.parentElement;
  }
  return document.scrollingElement instanceof HTMLElement ? document.scrollingElement : null;
}

function buildReorderedKeys(
  rules: GitIncludeRule[],
  sourceKey: string,
  targetKey: string,
  position: "before" | "after",
): string[] | null {
  if (sourceKey === targetKey) return null;
  const keys = rules.map((r) => r.sortKey);
  const fromIdx = keys.indexOf(sourceKey);
  const rawTargetIdx = keys.indexOf(targetKey);
  if (fromIdx < 0 || rawTargetIdx < 0) return null;
  let insertIdx = position === "after" ? rawTargetIdx + 1 : rawTargetIdx;
  if (fromIdx < insertIdx) insertIdx -= 1;
  if (insertIdx === fromIdx) return null;
  const next = [...keys];
  const [moved] = next.splice(fromIdx, 1);
  next.splice(insertIdx, 0, moved);
  return next;
}

function appendTrailingSlashIfOwnerPrefix(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed || trimmed.endsWith("/") || /\.git$/i.test(trimmed)) return null;
  const isScpOwner = /^[^@\s/]+@[^:\s/]+:[^/\s]+$/.test(trimmed);
  const isUrlOwner = /^(?:ssh|https?|git):\/\/[^/\s]+\/[^/\s?#]+$/i.test(trimmed);
  return isScpOwner || isUrlOwner ? `${trimmed}/` : null;
}

export function RulesPage() {
  const { zh, t } = useI18n();
  const committed = useAppStore((s) => s.committedConfig);
  const draft = useAppStore((s) => s.draftConfig);
  const compiledRules = useAppStore((s) => s.compiledRules);
  const externalRules = useAppStore((s) => s.externalRules);
  const keys = useAppStore((s) => s.keys);
  const issues = useAppStore((s) => s.issues);
  const applying = useAppStore((s) => s.applying);
  const commitOrStage = useAppStore((s) => s.commitOrStage);
  const addToast = useAppStore((s) => s.addToast);
  const navigateToProfile = useAppStore((s) => s.navigateToProfile);
  const navigateToKey = useAppStore((s) => s.navigateToKey);

  const [viewMode, setViewMode] = useState<"list" | "flow">("list");
  const [demoMode, setDemoMode] = useState(false);
  const [demoInput, setDemoInput] = useState("");
  const [demoQuery, setDemoQuery] = useState<string | null>(null);
  const demoData = useMemo(() => buildDualGithubDemo(zh), [zh]);
  const demoEval = useMemo(() => {
    if (!demoQuery) return { result: null, slashed: null as string | null };
    const exact = evaluateDemoRoute(demoQuery, demoData);
    if (exact.hits.length > 0) return { result: exact, slashed: null as string | null };
    const withSlash = appendTrailingSlashIfOwnerPrefix(demoQuery);
    if (withSlash) {
      const retry = evaluateDemoRoute(withSlash, demoData);
      if (retry.hits.length > 0) return { result: retry, slashed: withSlash };
    }
    return { result: exact, slashed: null as string | null };
  }, [demoQuery, demoData]);
  const demoResult = demoEval.result;
  const isDemoActive = viewMode === "flow" && demoMode;

  const [testInput, setTestInput] = useState("");
  const [testResult, setTestResult] = useState<RouteTestResult | null>(null);
  const [autoSlashedUrl, setAutoSlashedUrl] = useState<string | null>(null);
  const [testing, setTesting] = useState(false);
  const testSeqRef = useRef(0);
  const lastTestedInputRef = useRef("");

  const [customOpen, setCustomOpen] = useState(false);
  const [customKind, setCustomKind] = useState<RuleKind>("gitdir");
  const [customProfileId, setCustomProfileId] = useState("");
  const [customPattern, setCustomPattern] = useState("");
  const [addingCustom, setAddingCustom] = useState(false);
  const [pendingDeleteCustomRule, setPendingDeleteCustomRule] = useState<GitIncludeRule | null>(
    null,
  );

  // Pointer-based live-reordering drag state (bypasses Tauri v2's native file drop interception)
  const [dragMeta, setDragMeta] = useState<{
    key: string;
    kind: RuleKind;
    settling: boolean;
  } | null>(null);
  const [optimisticOrder, setOptimisticOrder] = useState<string[] | null>(null);
  const groupsContainerRef = useRef<HTMLDivElement | null>(null);
  const cleanupDragRef = useRef<(() => void) | null>(null);
  const isBusyDraggingRef = useRef(false);
  const pendingStyleResetRef = useRef<HTMLDivElement[]>([]);
  const orderSeqRef = useRef(0);

  const isReadOnly = committed.protectionMode === "read_only";
  const readOnlyTip = zh
    ? "当前处于只读模式，请先切换防串号模式"
    : "Read-only mode active; switch guard mode first";
  const hasCustomOrder = (draft.ruleOrder?.length ?? 0) > 0;
  const displayRules = useMemo(() => {
    if (!optimisticOrder) return compiledRules;
    const rank = new Map(optimisticOrder.map((k, i) => [k, i]));
    return [...compiledRules].sort((a, b) => {
      const ra = rank.get(a.sortKey) ?? Number.MAX_SAFE_INTEGER;
      const rb = rank.get(b.sortKey) ?? Number.MAX_SAFE_INTEGER;
      return ra - rb;
    });
  }, [compiledRules, optimisticOrder]);
  const displayIndexMap = useMemo(
    () => new Map(displayRules.map((r, i) => [r.sortKey, i])),
    [displayRules],
  );
  const gitdirRules = displayRules.filter((r) => r.kind === "gitdir");
  const remoteRules = displayRules.filter((r) => r.kind === "remote_url");
  const canReorderAny = gitdirRules.length > 1 || remoteRules.length > 1;
  const matchedConds = new Map(
    (testResult?.hits ?? []).map((h) => [h.rule.sortKey || h.rule.condition, h.isWinner]),
  );

  const evaluateLiveRoute = useCallback(
    async (val: string) => {
      const exact = await api.testRouteMatch(val, draft);
      if (exact.hits.length > 0) return { result: exact, slashed: null as string | null };
      const withSlash = appendTrailingSlashIfOwnerPrefix(val);
      if (withSlash) {
        const retry = await api.testRouteMatch(withSlash, draft);
        if (retry.hits.length > 0) return { result: retry, slashed: withSlash };
      }
      return { result: exact, slashed: null as string | null };
    },
    [draft],
  );

  const runTest = useCallback(
    async (inputOverride?: string) => {
      const val = (inputOverride ?? testInput).trim();
      if (!val) return;
      const seq = ++testSeqRef.current;
      lastTestedInputRef.current = val;
      setTesting(true);
      try {
        const { result, slashed } = await evaluateLiveRoute(val);
        if (seq === testSeqRef.current) {
          setTestResult(result);
          setAutoSlashedUrl(slashed);
        }
      } catch (err) {
        if (seq === testSeqRef.current) addToast("error", parseBackendError(err).message);
      } finally {
        if (seq === testSeqRef.current) setTesting(false);
      }
    },
    [testInput, evaluateLiveRoute, addToast],
  );

  const activeSimInput = isDemoActive ? demoInput : testInput;
  const activeSimResult = isDemoActive ? demoResult : testResult;
  const activeAutoSlashedUrl = isDemoActive ? demoEval.slashed : autoSlashedUrl;

  const handleToggleDemo = (nextDemo: boolean) => {
    setDemoMode(nextDemo);
    if (nextDemo && !demoQuery && demoData.scenarios.length > 0) {
      const first = demoData.scenarios[0].input;
      setDemoInput(first);
      setDemoQuery(first);
    }
  };

  const handleSimInputChange = (val: string) => {
    if (isDemoActive) setDemoInput(val);
    else setTestInput(val);
  };

  const handleRunSim = (override?: string) => {
    const val = (override ?? activeSimInput).trim();
    if (!val) return;
    if (isDemoActive) {
      setDemoInput(val);
      setDemoQuery(val);
    } else {
      if (override !== undefined) setTestInput(val);
      void runTest(val);
    }
  };

  const handleClearSim = () => {
    if (isDemoActive) {
      setDemoInput("");
      setDemoQuery(null);
    } else {
      testSeqRef.current++;
      setTesting(false);
      setTestInput("");
      setTestResult(null);
      setAutoSlashedUrl(null);
      lastTestedInputRef.current = "";
    }
  };

  // Re-evaluate the last submitted query whenever rules or protection mode change
  useEffect(() => {
    const query = lastTestedInputRef.current;
    if (!query) return;
    const seq = ++testSeqRef.current;
    evaluateLiveRoute(query)
      .then(({ result, slashed }) => {
        if (seq === testSeqRef.current) {
          setTestResult(result);
          setAutoSlashedUrl(slashed);
        }
      })
      .catch(() => {
        // Keep last valid output on background re-eval errors
      })
      .finally(() => {
        if (seq === testSeqRef.current) setTesting(false);
      });
  }, [compiledRules, draft.protectionMode, draft.defaultProfileId, evaluateLiveRoute]);

  const applyNewOrder = async (nextOrderedKeys: string[], reason: string) => {
    const next = structuredClone(draft);
    next.ruleOrder = nextOrderedKeys;
    await commitOrStage({ nextConfig: next, reason });
  };

  const reorderRule = async (
    sourceKey: string,
    targetKey: string,
    position: "before" | "after" = "before",
  ) => {
    if (isReadOnly || applying) return;
    const next = buildReorderedKeys(displayRules, sourceKey, targetKey, position);
    if (!next) return;
    const seq = ++orderSeqRef.current;
    setOptimisticOrder(next);
    try {
      await applyNewOrder(next, zh ? "调整路由规则优先级顺序" : "Reorder routing rules");
    } finally {
      if (orderSeqRef.current === seq) setOptimisticOrder(null);
    }
  };

  const applyNewOrderRef = useRef(applyNewOrder);
  applyNewOrderRef.current = applyNewOrder;
  const displayRulesRef = useRef(displayRules);
  displayRulesRef.current = displayRules;
  const zhRef = useRef(zh);
  zhRef.current = zh;

  useLayoutEffect(() => {
    if (dragMeta !== null || pendingStyleResetRef.current.length === 0) return;
    for (const el of pendingStyleResetRef.current) {
      el.style.transition = "";
      el.style.transform = "";
      el.style.willChange = "";
    }
    pendingStyleResetRef.current = [];
  }, [dragMeta, optimisticOrder]);

  useEffect(() => {
    return () => {
      cleanupDragRef.current?.();
    };
  }, []);

  const handleRowPointerDown = (
    e: React.PointerEvent<HTMLDivElement>,
    rule: GitIncludeRule,
  ) => {
    if (
      !e.isPrimary ||
      e.button !== 0 ||
      !rule.sortKey ||
      isBusyDraggingRef.current ||
      applying ||
      isReadOnly
    ) {
      return;
    }
    const targetEl = e.target as HTMLElement | null;
    if (targetEl?.closest('button, input, select, textarea, a, [role="switch"]')) return;

    const pointerId = e.pointerId;
    const sourceKey = rule.sortKey;
    const kind = rule.kind;
    const startX = e.clientX;
    const startY = e.clientY;
    const fromHandle = Boolean(targetEl?.closest('[data-drag-handle="true"]'));

    type RowSnapshot = { key: string; el: HTMLDivElement; top: number; height: number };
    let active = false;
    let items: RowSnapshot[] = [];
    let fromIdx = -1;
    let currentToIdx = -1;
    let dragSpan = 0;
    let minDy = 0;
    let maxDy = 0;
    let lastClientY = startY;
    let scrollParent: HTMLElement | null = null;
    let activateScrollTop = 0;
    let autoScrollRaf: number | null = null;
    let settleTimer: number | null = null;
    let detachSettleListener: (() => void) | null = null;

    const bodyStyle = document.body.style as CSSStyleDeclaration & { webkitUserSelect?: string };
    let prevUserSelect = "";
    let prevWebkitUserSelect = "";
    let prevCursor = "";

    const clearInlineStyles = (rows: RowSnapshot[]) => {
      for (const row of rows) {
        row.el.style.transition = "";
        row.el.style.transform = "";
        row.el.style.willChange = "";
      }
    };

    const restoreBodyStyles = () => {
      bodyStyle.userSelect = prevUserSelect;
      bodyStyle.webkitUserSelect = prevWebkitUserSelect;
      bodyStyle.cursor = prevCursor;
    };

    const stopAutoScroll = () => {
      if (autoScrollRaf !== null) {
        cancelAnimationFrame(autoScrollRaf);
        autoScrollRaf = null;
      }
    };

    const removeWindowListeners = () => {
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerup", onPointerUp);
      window.removeEventListener("pointercancel", onCancel);
      window.removeEventListener("blur", onCancel);
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("dragstart", onDragStart);
      stopAutoScroll();
    };

    const applySiblingShifts = (toIdx: number) => {
      for (let i = 0; i < items.length; i++) {
        if (i === fromIdx) continue;
        let offset = 0;
        if (toIdx < fromIdx && i >= toIdx && i < fromIdx) {
          offset = dragSpan;
        } else if (toIdx > fromIdx && i > fromIdx && i <= toIdx) {
          offset = -dragSpan;
        }
        items[i].el.style.transform =
          offset === 0 ? "translate3d(0, 0, 0)" : `translate3d(0, ${offset}px, 0)`;
      }
    };

    const updatePositions = () => {
      const scrollDelta = scrollParent ? scrollParent.scrollTop - activateScrollTop : 0;
      const rawDy = lastClientY - startY + scrollDelta;
      const clampedDy = Math.max(minDy, Math.min(maxDy, rawDy));
      const dragged = items[fromIdx];
      dragged.el.style.transform = `translate3d(0, ${clampedDy}px, 0) scale(1.008)`;

      let nextIdx = fromIdx;
      if (clampedDy < 0) {
        const leadingTop = dragged.top + clampedDy;
        for (let i = fromIdx - 1; i >= 0; i--) {
          if (leadingTop < items[i].top + items[i].height / 2) {
            nextIdx = i;
          } else {
            break;
          }
        }
      } else if (clampedDy > 0) {
        const leadingBottom = dragged.top + dragged.height + clampedDy;
        for (let i = fromIdx + 1; i < items.length; i++) {
          if (leadingBottom > items[i].top + items[i].height / 2) {
            nextIdx = i;
          } else {
            break;
          }
        }
      }

      if (nextIdx !== currentToIdx) {
        currentToIdx = nextIdx;
        applySiblingShifts(nextIdx);
      }
    };

    const stepAutoScroll = () => {
      autoScrollRaf = null;
      if (!active || !scrollParent) return;
      const isDoc = scrollParent === document.scrollingElement;
      const rect = isDoc
        ? { top: 0, bottom: window.innerHeight }
        : scrollParent.getBoundingClientRect();
      const edge = 48;
      let speed = 0;
      if (lastClientY < rect.top + edge) {
        const ratio = Math.min(1, (rect.top + edge - lastClientY) / edge);
        speed = -Math.ceil(ratio * 10);
      } else if (lastClientY > rect.bottom - edge) {
        const ratio = Math.min(1, (lastClientY - (rect.bottom - edge)) / edge);
        speed = Math.ceil(ratio * 10);
      }
      if (speed !== 0) {
        const prev = scrollParent.scrollTop;
        scrollParent.scrollTop += speed;
        if (scrollParent.scrollTop !== prev) {
          updatePositions();
          autoScrollRaf = requestAnimationFrame(stepAutoScroll);
        }
      }
    };

    const activate = () => {
      const container = groupsContainerRef.current;
      if (!container) return false;
      items = Array.from(container.querySelectorAll<HTMLDivElement>("[data-rule-sort-key]"))
        .filter((el) => el.dataset.ruleKind === kind && el.dataset.ruleSortKey)
        .map((el) => {
          const rect = el.getBoundingClientRect();
          return {
            key: el.dataset.ruleSortKey as string,
            el,
            top: rect.top,
            height: rect.height,
          };
        })
        .sort((a, b) => a.top - b.top);

      fromIdx = items.findIndex((it) => it.key === sourceKey);
      if (items.length < 2 || fromIdx < 0) return false;

      currentToIdx = fromIdx;
      const first = items[0];
      const last = items[items.length - 1];
      const dragged = items[fromIdx];
      dragSpan =
        fromIdx + 1 < items.length ? items[fromIdx + 1].top - dragged.top : dragged.height;
      minDy = first.top - dragged.top - 6;
      maxDy = last.top + last.height - (dragged.top + dragged.height) + 6;
      scrollParent = findScrollParent(container);
      activateScrollTop = scrollParent?.scrollTop ?? 0;

      active = true;
      isBusyDraggingRef.current = true;
      prevUserSelect = bodyStyle.userSelect;
      prevWebkitUserSelect = bodyStyle.webkitUserSelect ?? "";
      prevCursor = bodyStyle.cursor;
      bodyStyle.userSelect = "none";
      bodyStyle.webkitUserSelect = "none";
      bodyStyle.cursor = "grabbing";
      window.getSelection()?.removeAllRanges();

      for (let i = 0; i < items.length; i++) {
        const el = items[i].el;
        el.style.willChange = "transform";
        if (i === fromIdx) {
          el.style.transition = "box-shadow 160ms ease, border-radius 160ms ease";
        } else {
          el.style.transition = `transform ${SIBLING_SHIFT_MS}ms ${DRAG_EASE}`;
          el.style.transform = "translate3d(0, 0, 0)";
        }
      }

      setDragMeta({ key: sourceKey, kind, settling: false });
      return true;
    };

    const abortImmediately = () => {
      removeWindowListeners();
      if (settleTimer !== null) {
        window.clearTimeout(settleTimer);
        settleTimer = null;
      }
      detachSettleListener?.();
      detachSettleListener = null;
      if (active) {
        active = false;
        restoreBodyStyles();
      }
      if (items.length > 0) {
        clearInlineStyles(items);
        items = [];
      }
      isBusyDraggingRef.current = false;
      cleanupDragRef.current = null;
      setDragMeta(null);
    };

    const finish = (commit: boolean) => {
      removeWindowListeners();
      if (!active) {
        cleanupDragRef.current = null;
        return;
      }
      active = false;
      restoreBodyStyles();

      const finalToIdx = commit ? currentToIdx : fromIdx;
      const dragged = items[fromIdx];
      let targetDy = 0;
      if (finalToIdx < fromIdx) {
        targetDy = items[finalToIdx].top - dragged.top;
      } else if (finalToIdx > fromIdx) {
        targetDy =
          items[finalToIdx].top + items[finalToIdx].height - (dragged.top + dragged.height);
      }

      if (!commit && currentToIdx !== fromIdx) {
        applySiblingShifts(fromIdx);
      }

      setDragMeta({ key: sourceKey, kind, settling: true });
      dragged.el.style.transition = `transform ${DROP_SETTLE_MS}ms ${DRAG_EASE}, box-shadow ${DROP_SETTLE_MS}ms ease, border-radius ${DROP_SETTLE_MS}ms ease`;
      dragged.el.style.transform = `translate3d(0, ${targetDy}px, 0) scale(1)`;

      let settled = false;
      const finalize = () => {
        if (settled) return;
        settled = true;
        if (settleTimer !== null) {
          window.clearTimeout(settleTimer);
          settleTimer = null;
        }
        detachSettleListener?.();
        detachSettleListener = null;
        isBusyDraggingRef.current = false;
        cleanupDragRef.current = null;
        // Reset inline transforms synchronously inside useLayoutEffect right after React commits the new DOM order.
        pendingStyleResetRef.current = items.map((it) => it.el);

        if (finalToIdx !== fromIdx) {
          const nextKeys = buildReorderedKeys(
            displayRulesRef.current,
            sourceKey,
            items[finalToIdx].key,
            finalToIdx > fromIdx ? "after" : "before",
          );
          if (nextKeys) {
            const seq = ++orderSeqRef.current;
            setOptimisticOrder(nextKeys);
            setDragMeta(null);
            void applyNewOrderRef
              .current(
                nextKeys,
                zhRef.current ? "调整路由规则优先级顺序" : "Reorder routing rules",
              )
              .finally(() => {
                if (orderSeqRef.current === seq) setOptimisticOrder(null);
              });
            return;
          }
        }
        setDragMeta(null);
      };

      const onTransitionEnd = (ev: TransitionEvent) => {
        if (ev.target === dragged.el && ev.propertyName === "transform") {
          finalize();
        }
      };
      dragged.el.addEventListener("transitionend", onTransitionEnd);
      detachSettleListener = () => dragged.el.removeEventListener("transitionend", onTransitionEnd);
      settleTimer = window.setTimeout(finalize, DROP_SETTLE_MS + 40);
    };

    const onPointerMove = (ev: PointerEvent) => {
      if (ev.pointerId !== pointerId) return;
      lastClientY = ev.clientY;
      if (!active) {
        const dx = Math.abs(ev.clientX - startX);
        const dy = Math.abs(ev.clientY - startY);
        if (fromHandle ? dx < 3 && dy < 3 : dy < 4) return;
        if (!activate()) {
          abortImmediately();
          return;
        }
      }
      updatePositions();
      if (autoScrollRaf === null && scrollParent) {
        autoScrollRaf = requestAnimationFrame(stepAutoScroll);
      }
    };

    const onPointerUp = (ev: PointerEvent) => {
      if (ev.pointerId !== pointerId) return;
      finish(true);
    };

    const onCancel = (ev: Event) => {
      if (ev instanceof PointerEvent && ev.pointerId !== pointerId) return;
      finish(false);
    };

    const onKeyDown = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") finish(false);
    };

    const onDragStart = (ev: DragEvent) => {
      ev.preventDefault();
    };

    cleanupDragRef.current?.();
    cleanupDragRef.current = abortImmediately;
    window.addEventListener("pointermove", onPointerMove);
    window.addEventListener("pointerup", onPointerUp);
    window.addEventListener("pointercancel", onCancel);
    window.addEventListener("blur", onCancel);
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("dragstart", onDragStart);
  };

  const moveWithinGroup = async (
    group: GitIncludeRule[],
    index: number,
    delta: -1 | 1,
  ) => {
    if (applying || isReadOnly) return;
    const targetIdx = index + delta;
    if (targetIdx < 0 || targetIdx >= group.length) return;
    await reorderRule(
      group[index].sortKey,
      group[targetIdx].sortKey,
      delta === 1 ? "after" : "before",
    );
  };

  const resetOrder = async () => {
    if (applying || isReadOnly) return;
    await applyNewOrder(
      [],
      zh ? "恢复默认粒度排序（从粗到细）" : "Reset rules to default specificity order",
    );
  };

  const getParentDisabledReason = (rule: GitIncludeRule): string | null => {
    if (rule.external) return null;
    const prof = draft.profiles.find((p) => p.id === rule.profileId);
    if (prof && !prof.enabled) {
      return zh
        ? `所属账号「${prof.name}」已停用，请先在账号档案中启用`
        : `Parent profile "${prof.name}" is disabled`;
    }
    if (rule.autoGenerated && rule.scopeId && prof) {
      const sc = prof.scopes.find((s) => s.id === rule.scopeId);
      if (sc && !sc.enabled) {
        return zh
          ? "所属匹配范围已在账号档案中关闭，请前往编辑启用"
          : "Parent match scope is disabled in profile settings";
      }
    }
    return null;
  };

  const toggleRule = async (rule: GitIncludeRule, nextEnabled: boolean) => {
    if (applying || isReadOnly) return;
    const blocked = getParentDisabledReason(rule);
    if (blocked) {
      addToast("info", blocked);
      return;
    }
    const next = structuredClone(draft);
    if (!rule.autoGenerated) {
      const cr = next.customRules.find((c) => c.id === rule.id);
      if (cr) cr.enabled = nextEnabled;
    } else {
      const set = new Set(next.disabledRuleConditions);
      if (nextEnabled) {
        set.delete(rule.condition);
        set.delete(rule.sortKey);
      } else {
        // Store per-profile sortKey so disabling one colliding rule never hides another profile's rule.
        set.add(rule.sortKey || rule.condition);
      }
      next.disabledRuleConditions = Array.from(set);
    }
    await commitOrStage({
      nextConfig: next,
      reason: `${nextEnabled ? (zh ? "启用规则" : "Enable rule") : zh ? "停用规则" : "Disable rule"}: ${rule.pattern}`,
    });
  };

  const removeCustomRule = async (ruleId: string) => {
    if (applying || isReadOnly) return;
    const next = structuredClone(draft);
    next.customRules = next.customRules.filter((c) => c.id !== ruleId);
    await commitOrStage({
      nextConfig: next,
      reason: zh ? "删除自定义路由规则" : "Delete custom routing rule",
    });
  };

  const closeCustomModal = () => {
    if (addingCustom) return;
    setCustomOpen(false);
    setCustomKind("gitdir");
    setCustomPattern("");
  };

  const addCustomRule = async () => {
    const pid = customProfileId || draft.profiles[0]?.id;
    const rawPattern = customPattern.trim();
    if (!pid || !rawPattern || addingCustom || applying) return;
    const pattern = customKind === "gitdir" ? normalizeGitdirPath(rawPattern) : rawPattern;
    if (!pattern) return;
    const normForDup = (kind: RuleKind, p: string) =>
      kind === "gitdir" ? normalizeGitdirPath(p).toLowerCase() : p.trim().toLowerCase();
    const targetDupKey = normForDup(customKind, pattern);
    const duplicate = draft.customRules.some(
      (c) =>
        c.profileId === pid &&
        c.kind === customKind &&
        normForDup(c.kind, c.pattern) === targetDupKey,
    );
    if (duplicate) {
      addToast(
        "warning",
        zh ? "已存在相同的自定义规则，无需重复添加" : "An identical custom rule already exists",
      );
      return;
    }
    setAddingCustom(true);
    try {
      const next = structuredClone(draft);
      next.customRules.push({
        id: uid("cr"),
        profileId: pid,
        kind: customKind,
        pattern,
        enabled: true,
      });
      const ok = await commitOrStage({
        nextConfig: next,
        reason: `${zh ? "新增自定义规则" : "Add custom rule"}: ${pattern}`,
      });
      if (ok) {
        setCustomOpen(false);
        setCustomKind("gitdir");
        setCustomPattern("");
      }
    } finally {
      setAddingCustom(false);
    }
  };

  const mutateLocked = isReadOnly || applying;
  const mutateLockedTip = isReadOnly
    ? readOnlyTip
    : applying
      ? zh
        ? "正在应用配置，请稍候"
        : "Applying changes, please wait"
      : undefined;

  const renderRuleRow = (rule: GitIncludeRule, group?: GitIncludeRule[], groupIdx?: number) => {
    const hitState =
      matchedConds.get(rule.sortKey) ?? matchedConds.get(rule.condition);
    const isHit = hitState !== undefined;
    const isWinner = hitState === true;
    const canDrag = !rule.external && !mutateLocked && (group?.length ?? 0) > 1;
    const isGroupDragging = !rule.external && dragMeta?.kind === rule.kind;
    const isDraggedRow = isGroupDragging && dragMeta.key === rule.sortKey;
    const isLifted = isDraggedRow && !dragMeta.settling;
    const displayOrderNumber = optimisticOrder
      ? (displayIndexMap.get(rule.sortKey) ?? rule.orderIndex) + 1
      : rule.orderIndex + 1;

    const parentDisabledTip = getParentDisabledReason(rule);

    return (
      <div
        key={`${rule.sortKey || rule.condition}::${rule.id}`}
        data-rule-sort-key={canDrag ? rule.sortKey : undefined}
        data-rule-kind={canDrag ? rule.kind : undefined}
        onPointerDown={canDrag ? (e) => handleRowPointerDown(e, rule) : undefined}
        className={cn(
          "flex items-start sm:items-center justify-between gap-2 px-3.5 py-2.5 text-[12px] bg-card",
          !isLifted && "last:rounded-b-[11px]",
          !isGroupDragging && "transition-colors",
          canDrag && "select-none cursor-grab",
          !rule.enabled && (isDraggedRow ? "opacity-80" : "opacity-45"),
          isWinner && "bg-[linear-gradient(rgb(16_185_129/0.1),rgb(16_185_129/0.1))] bg-card",
          isHit && !isWinner && "bg-[linear-gradient(rgb(245_158_11/0.1),rgb(245_158_11/0.1))] bg-card",
          isDraggedRow && "relative z-30 border-t-transparent",
          isLifted &&
            "rounded-[8px] cursor-grabbing ring-1 ring-border shadow-[0_12px_28px_-6px_rgba(0,0,0,0.16),0_2px_8px_-2px_rgba(0,0,0,0.08)] dark:shadow-[0_16px_36px_-6px_rgba(0,0,0,0.6),0_0_0_1px_rgba(255,255,255,0.09)]",
        )}
      >
        <div className="flex items-center gap-2 min-w-0 flex-1">
          {canDrag ? (
            <span
              data-drag-handle="true"
              className={cn(
                "touch-none shrink-0 transition-colors",
                isLifted ? "text-foreground" : "text-muted-foreground/60 hover:text-foreground",
              )}
              title={t.rules.dragHint}
            >
              <GripVertical className="h-3.5 w-3.5" />
            </span>
          ) : (
            <span className="w-3.5 shrink-0" />
          )}

          {!rule.external && (
            <span className="w-6 shrink-0 text-right font-mono text-[10.5px] tabular-nums text-muted-foreground/70">
              #{displayOrderNumber}
            </span>
          )}

          <span
            className="h-2.5 w-2.5 rounded-full shrink-0"
            style={{ backgroundColor: rule.profileColor }}
          />
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="font-mono text-[11.5px] font-medium truncate max-w-full" title={rule.pattern}>
                {rule.pattern}
              </span>
              {rule.protocol && (
                <Badge variant="outline" className="font-mono text-[10px]">
                  {rule.protocol === "ssh"
                    ? "ssh://"
                    : rule.protocol === "scp"
                      ? "git@:"
                      : "https://"}
                </Badge>
              )}
              <Badge variant={rule.external ? "default" : rule.autoGenerated ? "outline" : "info"}>
                {rule.external
                  ? t.common.external
                  : rule.autoGenerated
                    ? t.rules.autoTag
                    : t.rules.customTag}
              </Badge>
              {rule.external && rule.afterManagedBlock === true && (
                <Badge
                  variant="warning"
                  title={
                    zh
                      ? "该外部规则位于 ~/.gitconfig 托管块之后；按 Git 后者生效原则，可能覆盖 SSHift 托管规则"
                      : "Appears after SSHift's managed block in ~/.gitconfig and can override managed rules (last-match-wins)"
                  }
                >
                  {zh ? "托管块后（可覆盖）" : "After managed (overrides)"}
                </Badge>
              )}
              {rule.external && rule.afterManagedBlock === false && (
                <Badge
                  variant="outline"
                  title={
                    zh
                      ? "该外部规则位于 ~/.gitconfig 托管块之前，SSHift 托管规则优先级更高"
                      : "Appears before SSHift's managed block in ~/.gitconfig"
                  }
                >
                  {zh ? "托管块前" : "Before managed"}
                </Badge>
              )}
              {isWinner && <Badge variant="success">{t.rules.winner}</Badge>}
              {isHit && !isWinner && <Badge variant="warning">{t.rules.overridden}</Badge>}
            </div>
            <div className="flex items-center gap-1.5 min-w-0 text-[11px] text-muted-foreground">
              <span className="truncate max-w-[160px]">{rule.profileName}</span>
              <span className="opacity-50 shrink-0">→</span>
              <span className="font-mono text-[10.5px] truncate" title={rule.targetPath}>
                {rule.targetPath}
              </span>
            </div>
          </div>
        </div>

        {!rule.external && (
          <div className="flex items-center gap-1 shrink-0">
            {group && groupIdx !== undefined && group.length > 1 && (
              <>
                <Button
                  variant="ghost"
                  size="icon-sm"
                  disabled={mutateLocked || groupIdx === 0}
                  aria-label={zh ? "上移优先级" : "Move up"}
                  title={mutateLockedTip ?? (zh ? "上移" : "Move up")}
                  onClick={() => void moveWithinGroup(group, groupIdx, -1)}
                  className="h-6 w-6 text-muted-foreground enabled:hover:text-foreground"
                >
                  <ArrowUp className="h-3 w-3" />
                </Button>
                <Button
                  variant="ghost"
                  size="icon-sm"
                  disabled={mutateLocked || groupIdx === group.length - 1}
                  aria-label={zh ? "下移优先级" : "Move down"}
                  title={mutateLockedTip ?? (zh ? "下移" : "Move down")}
                  onClick={() => void moveWithinGroup(group, groupIdx, 1)}
                  className="h-6 w-6 text-muted-foreground enabled:hover:text-foreground"
                >
                  <ArrowDown className="h-3 w-3" />
                </Button>
              </>
            )}
            <Switch
              className="ml-1"
              checked={rule.enabled}
              disabled={mutateLocked || Boolean(parentDisabledTip)}
              title={mutateLockedTip ?? parentDisabledTip ?? undefined}
              aria-label={rule.pattern}
              onCheckedChange={(v) => void toggleRule(rule, v)}
            />
            {!rule.autoGenerated && (
              <Button
                variant="ghost"
                size="icon-sm"
                disabled={mutateLocked}
                aria-label={t.common.delete}
                title={mutateLockedTip ?? t.common.delete}
                className="text-muted-foreground enabled:hover:text-red-500"
                onClick={() => setPendingDeleteCustomRule(rule)}
              >
                <Trash2 className="h-3.5 w-3.5" />
              </Button>
            )}
          </div>
        )}
      </div>
    );
  };

  return (
    <div className="space-y-5">
      {/* Clean Page Header */}
      <div className="flex items-start justify-between gap-4">
        <div className="min-w-0 flex-1">
          <h1 className="text-[21px] font-semibold tracking-[-0.025em]">{t.rules.title}</h1>
          <p className="mt-0.5 text-[12.5px] text-muted-foreground">{t.rules.subtitle}</p>
        </div>
        <Button
          className="shrink-0"
          disabled={mutateLocked || draft.profiles.length === 0}
          title={
            mutateLockedTip ??
            (draft.profiles.length === 0
              ? zh
                ? "请先新建至少一个账号档案"
                : "Create a profile first"
              : undefined)
          }
          onClick={() => {
            setCustomProfileId(draft.profiles[0]?.id ?? "");
            setCustomOpen(true);
          }}
        >
          <Plus className="h-3.5 w-3.5" />
          {t.rules.addCustom.replace(/^\+\s*/, "")}
        </Button>
      </div>

      {/* Unified View Switch Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <SegmentedControl<"list" | "flow">
          value={viewMode}
          onChange={setViewMode}
          options={[
            { value: "list", label: zh ? "列表" : "List", icon: List },
            { value: "flow", label: zh ? "链路图" : "Flow Map", icon: GitBranch },
          ]}
        />
        {viewMode === "list" ? (
          <div className="flex items-center gap-2">
            <Badge variant={hasCustomOrder ? "info" : "outline"}>
              {hasCustomOrder ? t.rules.customOrderActive : t.rules.autoOrderActive}
            </Badge>
            {hasCustomOrder && (
              <Button
                variant="outline"
                size="sm"
                disabled={mutateLocked}
                title={mutateLockedTip}
                onClick={() => void resetOrder()}
              >
                <RotateCcw className="h-3.5 w-3.5" />
                {t.rules.resetOrder}
              </Button>
            )}
          </div>
        ) : (
          <Button
            variant="outline"
            size="sm"
            onClick={() => handleToggleDemo(!demoMode)}
            className={cn(
              demoMode &&
                "border-accent-brand/45 bg-accent-brand/10 text-accent-brand hover:bg-accent-brand/15 hover:text-accent-brand",
            )}
          >
            <Sparkles className="h-3.5 w-3.5" />
            {demoMode
              ? zh
                ? "退出双 GitHub 示例"
                : "Exit Dual-GitHub Demo"
              : zh
                ? "双 GitHub 示例"
                : "Dual-GitHub Demo"}
          </Button>
        )}
      </div>

      {/* Live Route Simulator (List view keeps standalone simulator card; Flow view docks it cleanly inside the canvas card) */}
      {viewMode === "list" && (
        <Card className="p-4 space-y-3">
          <div>
            <h2 className="text-[13.5px] font-semibold">{t.rules.testerTitle}</h2>
            <p className="text-[11.5px] text-muted-foreground">{t.rules.testerHint}</p>
          </div>
          <div className="flex gap-2">
            <div className="relative min-w-0 flex-1">
              <Search className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 h-3.5 w-3.5 text-muted-foreground" />
              <Input
                className="pl-8 pr-7 font-mono text-[12px]"
                value={testInput}
                onChange={(e) => setTestInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void runTest();
                  if (e.key === "Escape") handleClearSim();
                }}
                placeholder={t.dashboard.routeTesterPlaceholder}
              />
              {(testInput || testResult) && (
                <button
                  type="button"
                  aria-label={zh ? "清空" : "Clear"}
                  onClick={handleClearSim}
                  className="absolute right-1.5 top-1/2 -translate-y-1/2 rounded p-0.5 text-muted-foreground/70 hover:bg-muted hover:text-foreground cursor-pointer"
                >
                  <X className="h-3 w-3" />
                </button>
              )}
            </div>
            <Button
              variant="outline"
              onClick={async () => {
                try {
                  const dir = await pickDirectory(t.profiles.pickDir);
                  if (dir) {
                    handleRunSim(dir);
                  }
                } catch (err) {
                  addToast("error", parseBackendError(err).message);
                }
              }}
              aria-label={t.profiles.pickDir}
              title={t.profiles.pickDir}
            >
              <FolderOpen className="h-3.5 w-3.5" />
            </Button>
            <Button disabled={testing || !testInput.trim()} onClick={() => void runTest()}>
              {testing ? t.common.loading : t.dashboard.routeTestBtn}
            </Button>
          </div>

          {testResult && (
          <div className="rounded-lg border border-border bg-muted/35 p-3.5 space-y-2.5 text-[12px]">
            {testResult.hasConflict && (
              <div className="flex items-center gap-2 rounded-md border border-amber-500/35 bg-amber-500/12 px-2.5 py-1.5 text-[11.5px] text-amber-800 dark:text-amber-300">
                <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                {t.rules.conflictWarn}
              </div>
            )}

            <div className="flex flex-wrap items-center justify-between gap-2">
              {testResult.winnerProfileId ? (
                <div className="flex flex-wrap items-center gap-2 min-w-0">
                  <CheckCircle2 className="h-4 w-4 text-emerald-500 shrink-0" />
                  <span className="font-semibold">
                    {testResult.winnerName || testResult.winnerProfileId}
                  </span>
                  {testResult.winnerEmail && (
                    <span className="font-mono text-muted-foreground truncate">
                      &lt;{testResult.winnerEmail}&gt;
                    </span>
                  )}
                  {testResult.fallbackUsed && (
                    <Badge variant="warning">{t.profiles.fallbackBadge}</Badge>
                  )}
                </div>
              ) : testResult.blockedByStrict ? (
                <div className="flex items-center gap-2 text-red-600 dark:text-red-400">
                  <XCircle className="h-4 w-4 shrink-0" />
                  <span>{t.rules.noHitStrict}</span>
                </div>
              ) : (
                <span className="text-muted-foreground">{t.rules.noHitReadOnly}</span>
              )}
              <span className="font-mono text-[11px] text-muted-foreground shrink-0">
                {zh ? `命中 ${testResult.hits.length} 条` : `${testResult.hits.length} hit(s)`}
              </span>
            </div>

            {autoSlashedUrl && (
              <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-muted-foreground">
                <span>
                  {zh ? "已自动补全尾斜杠，按此地址模拟匹配：" : "Auto-appended trailing slash:"}
                </span>
                <code className="rounded bg-background/70 px-1.5 py-[1px] font-mono text-[10.5px] text-foreground break-all">
                  {autoSlashedUrl}
                </code>
              </div>
            )}

            {testResult.detectedRemoteUrl && (
              <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-muted-foreground">
                <span>
                  {zh ? "已自动读取该仓库远程地址：" : "Detected repository remote:"}
                </span>
                <code className="rounded bg-background/70 px-1.5 py-[1px] font-mono text-[10.5px] text-foreground break-all">
                  {testResult.detectedRemoteUrl}
                </code>
              </div>
            )}

            {testResult.sshResolved && (
              <div className="border-t border-border/70 pt-2">
                <div className="mb-1 text-[11px] font-medium text-muted-foreground">
                  {t.rules.sshResolved}（<code className="font-mono">{testResult.sshResolved.inputHost}</code>）
                </div>
                <div className="flex flex-wrap gap-x-4 gap-y-1 text-[11px] text-muted-foreground">
                  <span>
                    {zh ? "服务器 " : "Host "}
                    <strong className="font-mono text-foreground">{testResult.sshResolved.hostname ?? "—"}</strong>
                  </span>
                  <span>
                    {zh ? "端口 " : "Port "}
                    <strong className="font-mono text-foreground">{testResult.sshResolved.port ?? 22}</strong>
                  </span>
                  <span>
                    {zh ? "用户 " : "User "}
                    <strong className="font-mono text-foreground">{testResult.sshResolved.user ?? "—"}</strong>
                  </span>
                  <span>
                    {zh ? "仅用指定密钥 " : "Strict key "}
                    <strong className="text-foreground">
                      {testResult.sshResolved.identitiesOnly ? (zh ? "是" : "yes") : zh ? "否" : "no"}
                    </strong>
                  </span>
                  {testResult.sshResolved.identityFiles.length > 0 && (
                    <span className="break-all">
                      {zh ? "私钥 " : "Key "}
                      <strong className="font-mono text-foreground">{testResult.sshResolved.identityFiles[0]}</strong>
                    </span>
                  )}
                </div>
              </div>
            )}
          </div>
          )}
        </Card>
      )}

      {viewMode === "flow" ? (
        <RouteFlowView
          zh={zh}
          config={isDemoActive ? demoData.config : draft}
          rules={isDemoActive ? demoData.rules : displayRules}
          keys={isDemoActive ? demoData.keys : keys}
          issues={isDemoActive ? [] : issues}
          testResult={activeSimResult}
          testInput={activeSimInput}
          autoSlashedUrl={activeAutoSlashedUrl}
          testing={!isDemoActive && testing}
          placeholder={
            isDemoActive
              ? "git@github.com:acme-org/api.git"
              : t.dashboard.routeTesterPlaceholder
          }
          pickDirLabel={t.profiles.pickDir}
          isDemo={isDemoActive}
          demoScenarios={demoData.scenarios}
          onInputChange={handleSimInputChange}
          onPickDir={async () => {
            try {
              const dir = await pickDirectory(t.profiles.pickDir);
              if (dir) handleRunSim(dir);
            } catch (err) {
              addToast("error", parseBackendError(err).message);
            }
          }}
          onToggleDemo={handleToggleDemo}
          onRunSample={(input) => handleRunSim(input)}
          onClearTest={handleClearSim}
          onOpenProfile={navigateToProfile}
          onOpenKey={navigateToKey}
        />
      ) : (
        <>
          {compiledRules.length > 0 && !isReadOnly && (canReorderAny || compiledRules.length > 1) && (
            <div className="text-[11.5px] text-muted-foreground flex items-center gap-1.5 px-0.5">
              <GripVertical className="h-3.5 w-3.5" />
              <span>
                {canReorderAny
                  ? t.rules.dragHint
                  : zh
                    ? "同一分组内有 2 条及以上规则时，可拖拽或使用上下按钮调整顺序"
                    : "Drag or use arrows to reorder once a group has 2 or more rules"}
              </span>
            </div>
          )}

          {compiledRules.length === 0 && externalRules.length === 0 ? (
        <Card className="empty-grid px-6 py-14 text-center">
          <div className="mx-auto mb-3 flex h-10 w-10 items-center justify-center rounded-[10px] border border-border bg-card surface-control">
            <ArrowLeftRight className="h-4.5 w-4.5 text-muted-foreground" />
          </div>
          <p className="text-[12.5px] text-muted-foreground">{t.rules.emptyRules}</p>
        </Card>
      ) : (
        <div ref={groupsContainerRef} className="space-y-4">
          {gitdirRules.length > 0 && (
            <Card
              className={cn(
                dragMeta?.kind === "gitdir" ? "overflow-visible relative z-20" : "overflow-hidden",
              )}
            >
              <div className="flex items-center justify-between rounded-t-[11px] border-b border-border bg-muted/35 px-4 py-2.5">
                <h3 className="text-[12.5px] font-semibold">{t.rules.gitdirGroup}</h3>
                <span className="font-mono text-[11px] text-muted-foreground">
                  {gitdirRules.length}
                </span>
              </div>
              <div
                className={cn(
                  "divide-y divide-border/70 rounded-b-[11px] transition-colors",
                  dragMeta?.kind === "gitdir" && "bg-muted/45",
                )}
              >
                {gitdirRules.map((r, i) => renderRuleRow(r, gitdirRules, i))}
              </div>
            </Card>
          )}

          {remoteRules.length > 0 && (
            <Card
              className={cn(
                dragMeta?.kind === "remote_url" ? "overflow-visible relative z-20" : "overflow-hidden",
              )}
            >
              <div className="flex items-center justify-between rounded-t-[11px] border-b border-border bg-muted/35 px-4 py-2.5">
                <h3 className="text-[12.5px] font-semibold">{t.rules.remoteGroup}</h3>
                <span className="font-mono text-[11px] text-muted-foreground">
                  {remoteRules.length}
                </span>
              </div>
              <div
                className={cn(
                  "divide-y divide-border/70 rounded-b-[11px] transition-colors",
                  dragMeta?.kind === "remote_url" && "bg-muted/45",
                )}
              >
                {remoteRules.map((r, i) => renderRuleRow(r, remoteRules, i))}
              </div>
            </Card>
          )}

          {externalRules.length > 0 && (
            <Card className="overflow-hidden">
              <div className="flex items-center justify-between border-b border-border bg-muted/35 px-4 py-2.5">
                <div className="flex items-center gap-2 min-w-0">
                  <h3 className="text-[12.5px] font-semibold text-muted-foreground">
                    {t.rules.externalGroup}
                  </h3>
                  {externalRules.some((r) => r.afterManagedBlock) && (
                    <Badge variant="warning" className="text-[10px]">
                      {zh ? "含托管块后规则" : "Has post-block overrides"}
                    </Badge>
                  )}
                </div>
                <span className="font-mono text-[11px] text-muted-foreground">
                  {externalRules.length}
                </span>
              </div>
              {externalRules.some((r) => r.afterManagedBlock) && (
                <div className="flex items-center gap-2 border-b border-border/70 bg-amber-500/8 px-4 py-2 text-[11.5px] text-amber-800 dark:text-amber-300">
                  <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                  <span>
                    {zh
                      ? "部分外部规则位于 ~/.gitconfig 托管块之后；按 Git 后者生效原则，它们可能覆盖 SSHift 托管的账号匹配。"
                      : "Some unmanaged rules sit after SSHift's managed block in ~/.gitconfig and may override managed rules (last-match-wins)."}
                  </span>
                </div>
              )}
              <div className="divide-y divide-border/70">
                {externalRules.map((r) => renderRuleRow(r))}
              </div>
            </Card>
          )}
        </div>
          )}
        </>
      )}

      {/* Custom Rule Modal */}
      <Modal
        open={customOpen}
        onClose={addingCustom ? undefined : closeCustomModal}
        title={t.rules.addCustom.replace(/^\+\s*/, "")}
        subtitle={
          zh
            ? "高级补充规则（优先级最高；日常建议在「账号档案」里直接配）"
            : "Advanced override rule (highest precedence; use Profiles for normal setup)"
        }
        widthClass="max-w-lg"
        footer={
          <>
            <span />
            <div className="flex items-center gap-2">
              <Button variant="outline" size="sm" disabled={addingCustom} onClick={closeCustomModal}>
                {t.common.cancel}
              </Button>
              <Button
                size="sm"
                disabled={addingCustom || !customPattern.trim() || !customProfileId}
                onClick={() => void addCustomRule()}
              >
                {addingCustom ? t.common.loading : t.common.add}
              </Button>
            </div>
          </>
        }
      >
        {(() => {
          const pickedProf = draft.profiles.find((p) => p.id === customProfileId);
          const firstEp = pickedProf?.endpoints[0];
          const hostSample = firstEp
            ? firstEp.isDefaultHost || firstEp.aliases.length === 0
              ? firstEp.hostname || "github.com"
              : firstEp.aliases[0]
            : "github.com";
          const isCustomPort =
            firstEp && firstEp.port !== 22 && hostSample === firstEp.hostname;
          const urlTemplates = isCustomPort
            ? [
                {
                  label: zh ? "整台服务器" : "Whole host",
                  value: `ssh://git@${hostSample}:${firstEp.port}/**`,
                },
                {
                  label: zh ? "指定分组" : "Org / group",
                  value: `ssh://git@${hostSample}:${firstEp.port}/team/**`,
                },
                {
                  label: zh ? "单个仓库" : "Single repo",
                  value: `ssh://git@${hostSample}:${firstEp.port}/team/repo.git`,
                },
              ]
            : [
                {
                  label: zh ? "某用户全部仓库" : "All by user/org",
                  value: `git@${hostSample}:username/**`,
                },
                {
                  label: zh ? "整台服务器" : "Whole host",
                  value: `git@${hostSample}:*/**`,
                },
                {
                  label: zh ? "单个仓库" : "Single repo",
                  value: `git@${hostSample}:username/repo.git`,
                },
                {
                  label: "HTTPS",
                  value: `https://${firstEp?.hostname || "github.com"}/username/**`,
                },
              ];

          return (
            <div className="space-y-3.5">
              <div>
                <Label>{t.rules.customProfile}</Label>
                <Select
                  value={customProfileId}
                  onChange={(e) => setCustomProfileId(e.target.value)}
                >
                  {draft.profiles.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name} ({p.gitUserEmail})
                    </option>
                  ))}
                </Select>
              </div>

              <div>
                <div className="mb-1 flex items-center gap-1">
                  <span className="text-[11.5px] font-medium text-muted-foreground">
                    {zh ? "匹配方式" : "Match by"}
                  </span>
                  <InfoTip
                    content={
                      zh
                        ? "「按本地文件夹」对该目录下所有项目生效；「按远程仓库地址」根据仓库 remote URL 自动匹配，与本地存放目录无关。"
                        : "Folder matches every repo inside a local directory. Remote URL matches by repository remote address regardless of folder."
                    }
                  />
                </div>
                <Select
                  value={customKind}
                  onChange={(e) => {
                    setCustomKind(e.target.value as RuleKind);
                    setCustomPattern("");
                  }}
                >
                  <option value="gitdir">
                    {zh ? "按本地文件夹（目录内全部项目）" : "Local folder (all repos inside)"}
                  </option>
                  <option value="remote_url">
                    {zh
                      ? "按远程仓库地址（不限本地目录）"
                      : "Remote repo URL (any local folder)"}
                  </option>
                </Select>
              </div>

              <div>
                <div className="mb-1 flex items-center gap-1">
                  <span className="text-[11.5px] font-medium text-muted-foreground">
                    {customKind === "gitdir"
                      ? zh
                        ? "本地文件夹路径"
                        : "Local folder path"
                      : zh
                        ? "仓库地址规则"
                        : "Remote URL pattern"}
                  </span>
                  <InfoTip
                    content={
                      customKind === "gitdir"
                        ? zh
                          ? "填写或选择本地目录（支持 ~/ 开头），该目录及其子文件夹里的所有 Git 仓库都会套用此账号。"
                          : "Choose or enter a local directory (supports ~/). Applies to all Git repos inside it."
                        : zh
                          ? "支持通配符：** 匹配任意多级路径，* 匹配单级名称。例如 git@github.com:alice/** 表示 alice 下的全部仓库。"
                          : "Supports wildcards: ** matches any nested path, * matches a single segment (e.g. git@github.com:alice/**)."
                    }
                  />
                </div>
                <div className="flex gap-2">
                  <Input
                    className="font-mono"
                    value={customPattern}
                    onChange={(e) => setCustomPattern(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" && customPattern.trim() && customProfileId) {
                        void addCustomRule();
                      }
                    }}
                    placeholder={
                      customKind === "gitdir"
                        ? zh
                          ? "如 ~/projects/work/（或点右侧选文件夹）"
                          : "e.g. ~/projects/work/"
                        : urlTemplates[0].value
                    }
                  />
                  {customKind === "gitdir" && (
                    <Button
                      variant="outline"
                      aria-label={t.profiles.pickDir}
                      title={t.profiles.pickDir}
                      onClick={async () => {
                        try {
                          const dir = await pickDirectory(t.profiles.pickDir);
                          if (dir) setCustomPattern(dir);
                        } catch (err) {
                          addToast("error", parseBackendError(err).message);
                        }
                      }}
                    >
                      <FolderOpen className="h-3.5 w-3.5" />
                    </Button>
                  )}
                </div>

                {customKind === "remote_url" && (
                  <div className="mt-2 flex flex-wrap items-center gap-1.5">
                    <span className="text-[11px] text-muted-foreground">
                      {zh ? "填入模板：" : "Templates:"}
                    </span>
                    {urlTemplates.map((tpl) => (
                      <button
                        key={tpl.label}
                        type="button"
                        onClick={() => setCustomPattern(tpl.value)}
                        title={tpl.value}
                        className="rounded-[5px] border border-border bg-card px-1.5 py-[2px] text-[10.5px] text-muted-foreground hover:border-foreground/30 hover:text-foreground cursor-pointer transition-colors"
                      >
                        {tpl.label}
                      </button>
                    ))}
                  </div>
                )}
              </div>
            </div>
          );
        })()}
      </Modal>

      {/* Confirm Delete Custom Rule Modal */}
      <Modal
        open={Boolean(pendingDeleteCustomRule)}
        onClose={() => setPendingDeleteCustomRule(null)}
        title={zh ? "删除自定义路由规则？" : "Delete custom routing rule?"}
        widthClass="max-w-sm"
        footer={
          <>
            <span />
            <div className="flex items-center gap-2">
              <Button
                variant="outline"
                size="sm"
                onClick={() => setPendingDeleteCustomRule(null)}
              >
                {t.common.cancel}
              </Button>
              <Button
                variant="destructive"
                size="sm"
                disabled={mutateLocked}
                onClick={() => {
                  const target = pendingDeleteCustomRule;
                  setPendingDeleteCustomRule(null);
                  if (target) void removeCustomRule(target.id);
                }}
              >
                {t.common.delete}
              </Button>
            </div>
          </>
        }
      >
        {pendingDeleteCustomRule && (
          <p className="text-[12.5px] leading-relaxed text-muted-foreground">
            {zh ? "确认删除自定义规则 " : "Delete custom rule "}
            <code className="rounded bg-muted px-1.5 py-0.5 font-mono text-[11.5px] text-foreground break-all">
              {pendingDeleteCustomRule.pattern}
            </code>
            {zh
              ? `（关联账号「${pendingDeleteCustomRule.profileName}」）吗？`
              : ` (for "${pendingDeleteCustomRule.profileName}")?`}
          </p>
        )}
      </Modal>
    </div>
  );
}
