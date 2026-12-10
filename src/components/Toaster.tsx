import { AlertCircle, AlertTriangle, CheckCircle2, Info, X } from "lucide-react";
import { useAppStore, useI18n } from "@/stores/appStore";
import { cn } from "@/lib/utils";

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
      className="fixed bottom-4 right-4 z-[60] flex max-w-sm flex-col gap-2 pointer-events-none"
    >
      {toasts.map((toast) => (
        <div
          key={toast.id}
          data-sshift-floating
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
          <span className="flex-1 leading-snug text-foreground">{toast.message}</span>
          <button
            type="button"
            onClick={() => remove(toast.id)}
            aria-label={t.common.close}
            className="text-muted-foreground hover:text-foreground cursor-pointer"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      ))}
    </div>
  );
}
