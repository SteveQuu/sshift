import { useEffect, useRef, useState } from "react";
import { AlertCircle, AlertTriangle, CheckCircle2, Info, X } from "lucide-react";
import { useAppStore, useI18n, type ToastItem } from "@/stores/appStore";
import { cn } from "@/lib/utils";

function ToastCard({
  toast,
  closeLabel,
  onDismiss,
}: {
  toast: ToastItem;
  closeLabel: string;
  onDismiss: (id: string) => void;
}) {
  const defaultDuration = toast.kind === "error" || toast.kind === "warning" ? 8000 : 4200;
  const remainingRef = useRef(toast.durationMs ?? defaultDuration);
  const startedAtRef = useRef(Date.now());
  const [paused, setPaused] = useState(false);

  useEffect(() => {
    if (paused) return;
    startedAtRef.current = Date.now();
    const timer = window.setTimeout(() => {
      onDismiss(toast.id);
    }, Math.max(0, remainingRef.current));
    return () => {
      window.clearTimeout(timer);
      const elapsed = Date.now() - startedAtRef.current;
      remainingRef.current = Math.max(0, remainingRef.current - elapsed);
    };
  }, [paused, toast.id, onDismiss]);

  return (
    <div
      data-sshift-floating
      onMouseEnter={() => setPaused(true)}
      onMouseLeave={() => setPaused(false)}
      onFocus={() => setPaused(true)}
      onBlur={() => setPaused(false)}
      className={cn(
        "pointer-events-auto flex items-start gap-2 rounded-[10px] border bg-popover px-3.5 py-2.5 text-[12.5px] surface-overlay animate-modal-in",
        toast.kind === "success" && "border-emerald-500/30",
        toast.kind === "error" && "border-red-500/35",
        toast.kind === "warning" && "border-amber-500/30",
        toast.kind === "info" && "border-border",
      )}
    >
      {toast.kind === "success" && (
        <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-emerald-500" />
      )}
      {toast.kind === "error" && (
        <AlertCircle className="mt-0.5 h-4 w-4 shrink-0 text-red-500" />
      )}
      {toast.kind === "warning" && (
        <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-500" />
      )}
      {toast.kind === "info" && (
        <Info className="mt-0.5 h-4 w-4 shrink-0 text-muted-foreground" />
      )}
      <span className="flex-1 leading-snug text-foreground break-words select-text">
        {toast.message}
      </span>
      <button
        type="button"
        onClick={() => onDismiss(toast.id)}
        aria-label={closeLabel}
        className="-m-1 shrink-0 rounded-[6px] p-1 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring cursor-pointer"
      >
        <X className="h-3.5 w-3.5" />
      </button>
    </div>
  );
}

export function Toaster() {
  const { zh, t } = useI18n();
  const toasts = useAppStore((s) => s.toasts);
  const remove = useAppStore((s) => s.removeToast);

  if (toasts.length === 0) return null;

  return (
    <div
      role="region"
      aria-live="polite"
      aria-label={zh ? "通知" : "Notifications"}
      className="fixed top-[56px] right-4 z-[60] flex max-w-sm flex-col gap-2 pointer-events-none"
    >
      {toasts.map((toast) => (
        <ToastCard
          key={toast.id}
          toast={toast}
          closeLabel={t.common.close}
          onDismiss={remove}
        />
      ))}
    </div>
  );
}
