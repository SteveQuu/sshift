import { useState } from "react";
import { Plus, X } from "lucide-react";
import { cn } from "@/lib/utils";
import { useI18n } from "@/stores/appStore";

export function TagInput({
  values,
  onChange,
  placeholder,
  mono = true,
  disabled,
  className,
  action,
  maxVisible,
}: {
  values: string[];
  onChange: (next: string[]) => void;
  placeholder?: string;
  mono?: boolean;
  disabled?: boolean;
  className?: string;
  action?: React.ReactNode;
  maxVisible?: number;
}) {
  const { zh } = useI18n();
  const [text, setText] = useState("");
  const [expanded, setExpanded] = useState(false);

  const add = (raw?: string) => {
    const src = (raw ?? text).trim();
    if (!src) return;
    const parts = src
      .split(/[,\n]+/)
      .map((s) => s.trim())
      .filter(Boolean);
    const next = [...values];
    for (const p of parts) {
      if (!next.includes(p)) next.push(p);
    }
    onChange(next);
    setText("");
  };

  const canFold = Boolean(maxVisible && values.length > maxVisible);
  const shown = canFold && !expanded ? values.slice(0, maxVisible) : values;
  const hiddenCount = values.length - shown.length;

  return (
    <div className={cn("space-y-1.5", className)}>
      <div className="flex gap-1.5">
        <input
          value={text}
          disabled={disabled}
          onChange={(e) => setText(e.target.value)}
          onBlur={() => {
            if (text.trim()) add();
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              add();
            } else if (e.key === "Backspace" && !text && values.length > 0) {
              onChange(values.slice(0, -1));
            }
          }}
          placeholder={placeholder}
          className={cn(
            "flex h-[30px] min-w-0 flex-1 rounded-[7px] border border-input bg-card px-2.5 text-[12px] text-foreground placeholder:text-muted-foreground/60 shadow-[inset_0_1px_1.5px_rgba(0,0,0,0.03)] dark:shadow-[inset_0_1px_2px_rgba(0,0,0,0.22)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:border-foreground/30",
            mono && "font-mono",
          )}
        />
        <button
          type="button"
          disabled={disabled || !text.trim()}
          onClick={() => add()}
          aria-label={zh ? "添加标签" : "Add item"}
          className="inline-flex h-[30px] shrink-0 items-center gap-1 rounded-[7px] border border-border bg-card px-2.5 text-[12px] font-medium text-foreground surface-control hover:bg-accent disabled:opacity-40 cursor-pointer transition-colors"
        >
          <Plus className="h-3.5 w-3.5" />
        </button>
        {action}
      </div>
      {values.length > 0 && (
        <div
          className={cn(
            "flex flex-wrap gap-1.5",
            expanded && canFold && "max-h-[144px] overflow-y-auto pr-0.5",
          )}
        >
          {shown.map((v) => (
            <span
              key={v}
              title={v}
              className={cn(
                "inline-flex max-w-full items-center gap-1 rounded-md border border-border bg-muted/80 px-2 py-0.5 text-[11.5px] text-foreground",
                mono && "font-mono",
              )}
            >
              <span className="truncate">{v}</span>
              {!disabled && (
                <button
                  type="button"
                  onClick={() => onChange(values.filter((x) => x !== v))}
                  aria-label={zh ? `移除 ${v}` : `Remove ${v}`}
                  className="shrink-0 rounded p-0.5 text-muted-foreground hover:bg-accent hover:text-foreground cursor-pointer"
                >
                  <X className="h-3 w-3" />
                </button>
              )}
            </span>
          ))}
          {canFold && (
            <button
              type="button"
              onClick={() => setExpanded((e) => !e)}
              className="inline-flex items-center rounded-md border border-dashed border-border bg-card px-2 py-0.5 text-[11px] font-medium text-muted-foreground hover:border-foreground/30 hover:text-foreground cursor-pointer transition-colors"
            >
              {expanded
                ? zh
                  ? "收起"
                  : "Collapse"
                : zh
                  ? `展开其余 ${hiddenCount} 项`
                  : `+${hiddenCount} more`}
            </button>
          )}
        </div>
      )}
    </div>
  );
}
