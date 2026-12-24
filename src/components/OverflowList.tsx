import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Check, Copy } from "lucide-react";
import { useTopOverlayEscape } from "@/components/ui";
import { cn, copyToClipboard } from "@/lib/utils";
import { useAppStore, useI18n } from "@/stores/appStore";

/**
 * Displays deduplicated copyable SSH alias chips with graceful overflow capping.
 * - `mode="popover"`: ideal for compact single-line rows & tables (never inflates row height).
 * - `mode="inline"`: expands remaining chips in place with a collapse toggle.
 */
export function AliasChipList({
  aliases,
  excludeHost,
  maxVisible = 2,
  mode = "popover",
  showCopyIcon = true,
  chipClassName,
  maxChipWidthClass = "max-w-[140px]",
}: {
  aliases: string[];
  excludeHost?: string;
  maxVisible?: number;
  mode?: "popover" | "inline";
  showCopyIcon?: boolean;
  chipClassName?: string;
  maxChipWidthClass?: string;
}) {
  const { zh, t } = useI18n();
  const addToast = useAppStore((s) => s.addToast);

  const [expanded, setExpanded] = useState(false);
  const [copiedAlias, setCopiedAlias] = useState<string | null>(null);
  const [popoverPos, setPopoverPos] = useState<{
    left: number;
    top: number;
    above: boolean;
  } | null>(null);

  const triggerRef = useRef<HTMLButtonElement>(null);
  const popoverRef = useRef<HTMLDivElement>(null);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const uniqueAliases = useMemo(() => {
    const excluded = excludeHost?.trim().toLowerCase() ?? "";
    const seen = new Set<string>();
    const out: string[] = [];
    for (const raw of aliases) {
      const clean = raw.trim();
      if (!clean) continue;
      const lower = clean.toLowerCase();
      if (excluded && lower === excluded) continue;
      if (seen.has(lower)) continue;
      seen.add(lower);
      out.push(clean);
    }
    return out;
  }, [aliases, excludeHost]);

  const popoverWidth = 240;

  const computePopoverPos = useCallback(() => {
    const rect = triggerRef.current?.getBoundingClientRect();
    if (!rect) return null;
    const width = Math.min(popoverWidth, window.innerWidth - 24);
    const left = Math.max(12, Math.min(window.innerWidth - width - 12, rect.left));
    const spaceBelow = window.innerHeight - rect.bottom;
    const above = spaceBelow < 200 && rect.top > spaceBelow;
    return {
      left,
      top: above ? rect.top - 5 : rect.bottom + 5,
      above,
    };
  }, []);

  const closePopover = useCallback(() => setPopoverPos(null), []);
  useTopOverlayEscape(popoverPos !== null, closePopover);

  useEffect(() => {
    if (!popoverPos) return;
    const onPointerDown = (e: MouseEvent) => {
      const target = e.target as Node;
      if (
        triggerRef.current?.contains(target) ||
        popoverRef.current?.contains(target)
      ) {
        return;
      }
      setPopoverPos(null);
    };
    const onReposition = () => setPopoverPos(computePopoverPos());

    window.addEventListener("mousedown", onPointerDown);
    window.addEventListener("scroll", onReposition, true);
    window.addEventListener("resize", onReposition);
    return () => {
      window.removeEventListener("mousedown", onPointerDown);
      window.removeEventListener("scroll", onReposition, true);
      window.removeEventListener("resize", onReposition);
    };
  }, [popoverPos !== null, computePopoverPos]);

  if (uniqueAliases.length === 0) return null;

  const hasOverflow = uniqueAliases.length > maxVisible;
  const visible =
    mode === "inline" && expanded ? uniqueAliases : uniqueAliases.slice(0, maxVisible);
  const hidden = uniqueAliases.slice(maxVisible);

  const handleCopy = async (alias: string) => {
    const ok = await copyToClipboard(alias);
    if (!ok) {
      addToast("error", zh ? "复制失败，请重试" : "Failed to copy to clipboard");
      return;
    }
    setCopiedAlias(alias);
    addToast("success", `${t.common.copied}: ${alias}`);
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
    }
    copyTimerRef.current = window.setTimeout(() => {
      copyTimerRef.current = null;
      setCopiedAlias((curr) => (curr === alias ? null : curr));
    }, 1400);
  };

  return (
    <>
      {visible.map((alias) => (
        <button
          key={alias}
          type="button"
          title={`${alias} · ${t.profiles.aliasHint}`}
          onClick={(e) => {
            e.stopPropagation();
            void handleCopy(alias);
          }}
          className={cn(
            "inline-flex items-center gap-1 rounded-[4px] border border-border bg-muted/70 px-1.5 py-[0.5px] font-mono text-[10px] text-foreground/85 hover:border-foreground/30 cursor-pointer transition-colors",
            maxChipWidthClass,
            chipClassName,
          )}
        >
          <span className="truncate">{alias}</span>
          {showCopyIcon && <Copy className="h-2.5 w-2.5 shrink-0 opacity-45" />}
        </button>
      ))}

      {hasOverflow && mode === "popover" && (
        <button
          ref={triggerRef}
          type="button"
          title={`${zh ? "查看全部别名" : "View all aliases"} (${uniqueAliases.length}):\n${hidden.join("\n")}`}
          onClick={(e) => {
            e.stopPropagation();
            setPopoverPos((curr) => (curr ? null : computePopoverPos()));
          }}
          className={cn(
            "inline-flex shrink-0 items-center rounded-[4px] border border-border bg-background px-1.5 py-[0.5px] font-mono text-[10px] tabular-nums text-muted-foreground hover:border-foreground/30 hover:text-foreground cursor-pointer transition-colors",
            popoverPos && "border-foreground/35 text-foreground",
          )}
        >
          +{hidden.length}
        </button>
      )}

      {hasOverflow && mode === "inline" && (
        <button
          type="button"
          title={expanded ? undefined : hidden.join("\n")}
          onClick={(e) => {
            e.stopPropagation();
            setExpanded((v) => !v);
          }}
          className="inline-flex shrink-0 items-center rounded-[4px] border border-dashed border-border px-1.5 py-[0.5px] text-[10px] tabular-nums text-muted-foreground hover:border-foreground/30 hover:text-foreground cursor-pointer transition-colors"
        >
          {expanded ? (zh ? "收起" : "Less") : `+${hidden.length}`}
        </button>
      )}

      {popoverPos &&
        typeof document !== "undefined" &&
        createPortal(
          <div
            ref={popoverRef}
            data-sshift-floating
            style={{
              left: popoverPos.left,
              top: popoverPos.top,
              width: Math.min(popoverWidth, window.innerWidth - 24),
              transform: popoverPos.above ? "translateY(-100%)" : "none",
            }}
            className="pointer-events-auto fixed z-[95] overflow-hidden rounded-[9px] border border-border bg-popover p-1.5 text-popover-foreground surface-overlay"
          >
            <div className="flex items-center justify-between px-2 py-1 text-[10.5px] text-muted-foreground">
              <span>{zh ? "全部 SSH 别名（点击复制）" : "All SSH aliases (click to copy)"}</span>
              <span className="font-mono tabular-nums">{uniqueAliases.length}</span>
            </div>
            <div className="max-h-[210px] space-y-0.5 overflow-y-auto">
              {uniqueAliases.map((alias) => {
                const copied = copiedAlias === alias;
                return (
                  <button
                    key={alias}
                    type="button"
                    title={alias}
                    onClick={() => void handleCopy(alias)}
                    className="flex w-full items-center justify-between gap-2 rounded-[6px] px-2 py-1.5 text-left font-mono text-[11px] text-foreground hover:bg-accent cursor-pointer transition-colors"
                  >
                    <span className="truncate">{alias}</span>
                    {copied ? (
                      <Check className="h-3 w-3 shrink-0 text-emerald-600" />
                    ) : (
                      <Copy className="h-3 w-3 shrink-0 opacity-45" />
                    )}
                  </button>
                );
              })}
            </div>
          </div>,
          document.body,
        )}
    </>
  );
}

/**
 * Generic inline overflow wrapper for chip/pill strips (references, scan roots, snapshot files).
 */
export function OverflowChipList<T>({
  items,
  maxVisible,
  renderItem,
  getHiddenLabel,
}: {
  items: T[];
  maxVisible: number;
  renderItem: (item: T, index: number) => ReactNode;
  getHiddenLabel?: (item: T) => string;
}) {
  const { zh } = useI18n();
  const [expanded, setExpanded] = useState(false);

  const hasOverflow = items.length > maxVisible;
  const shown = expanded ? items : items.slice(0, maxVisible);
  const hidden = items.slice(maxVisible);
  const hiddenTitle =
    !expanded && getHiddenLabel ? hidden.map(getHiddenLabel).join("\n") : undefined;

  return (
    <>
      {shown.map((item, idx) => renderItem(item, idx))}
      {hasOverflow && (
        <button
          type="button"
          title={hiddenTitle}
          onClick={() => setExpanded((v) => !v)}
          className="inline-flex shrink-0 items-center rounded-full border border-dashed border-border px-2 py-[1px] text-[10.5px] tabular-nums text-muted-foreground hover:border-foreground/30 hover:text-foreground cursor-pointer transition-colors"
        >
          {expanded ? (zh ? "收起" : "Less") : `+${hidden.length}`}
        </button>
      )}
    </>
  );
}
