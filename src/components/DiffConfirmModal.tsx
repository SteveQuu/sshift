import { AlertCircle, AlertTriangle, Info, RefreshCw, ShieldCheck } from "lucide-react";
import { DiffViewer } from "@/components/DiffViewer";
import { Badge, Button, Modal } from "@/components/ui";
import { useAppStore, useI18n } from "@/stores/appStore";

export function DiffConfirmModal() {
  const { zh, t } = useI18n();
  const pending = useAppStore((s) => s.pendingDiff);
  const committedProtectionMode = useAppStore((s) => s.committedConfig.protectionMode);
  const applying = useAppStore((s) => s.applying);
  const loading = useAppStore((s) => s.loading);
  const close = useAppStore((s) => s.closeDiffPreview);
  const confirm = useAppStore((s) => s.confirmPendingApply);
  const loadBootstrap = useAppStore((s) => s.loadBootstrap);

  if (!pending) return null;

  const { preview, forced, reason, externalConflictPath } = pending;
  const readOnlyLocked =
    committedProtectionMode === "read_only" && pending.draftConfig.protectionMode === "read_only";

  return (
    <Modal
      open={Boolean(pending)}
      onClose={applying ? undefined : close}
      title={t.diffModal.title}
      subtitle={reason}
      badge={
        forced ? <Badge variant="warning">{t.diffModal.forcedTag}</Badge> : undefined
      }
      widthClass="max-w-4xl"
      footer={
        <>
          <div className="flex items-center gap-1.5 min-w-0 text-[11.5px] text-muted-foreground">
            <ShieldCheck className="h-3.5 w-3.5 text-emerald-500 shrink-0" />
            <span className="min-w-0 break-words">{t.diffModal.autoBackupNote}</span>
          </div>
          <div className="flex items-center gap-2 shrink-0">
            <Button variant="outline" disabled={applying || loading} onClick={close}>
              {t.common.cancel}
            </Button>
            {externalConflictPath ? (
              <Button
                variant="default"
                disabled={loading}
                onClick={async () => {
                  close();
                  await loadBootstrap();
                }}
              >
                <RefreshCw className={loading ? "h-3.5 w-3.5 animate-spin" : "h-3.5 w-3.5"} />
                {t.diffModal.reloadLatest}
              </Button>
            ) : (
              <Button
                variant="default"
                disabled={applying || preview.hasErrors || readOnlyLocked}
                title={
                  preview.hasErrors
                    ? t.diffModal.cannotApplyErrors
                    : readOnlyLocked
                      ? t.protection.readOnlyBanner
                      : undefined
                }
                onClick={() => void confirm()}
              >
                {applying ? t.common.loading : t.common.confirmApply}
              </Button>
            )}
          </div>
        </>
      }
    >
      <div className="space-y-4">
        {externalConflictPath && (
          <div className="rounded-lg border border-red-500/35 bg-red-500/10 p-3.5 text-[12.5px]">
            <div className="flex items-center gap-2 font-semibold text-red-700 dark:text-red-400">
              <AlertCircle className="h-4 w-4" />
              {t.diffModal.externalConflict}
            </div>
            <p className="mt-1 text-red-700/90 dark:text-red-300/90">
              {t.diffModal.externalConflictDesc}
            </p>
            <p className="mt-1 font-mono text-[11.5px] text-red-600 dark:text-red-400 break-all">
              {externalConflictPath}
            </p>
          </div>
        )}

        {preview.issues.length > 0 && (
          <div className="space-y-1.5">
            {preview.issues.map((issue, idx) => (
              <div
                key={idx}
                className={
                  issue.severity === "error"
                    ? "flex items-start gap-2 rounded-lg border border-red-500/30 bg-red-500/10 px-3 py-2 text-[12px] text-red-700 dark:text-red-300"
                    : issue.severity === "warning"
                      ? "flex items-start gap-2 rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-[12px] text-amber-800 dark:text-amber-300"
                      : "flex items-start gap-2 rounded-lg border border-blue-500/25 bg-blue-500/8 px-3 py-2 text-[12px] text-blue-700 dark:text-blue-300"
                }
              >
                {issue.severity === "error" ? (
                  <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                ) : issue.severity === "warning" ? (
                  <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                ) : (
                  <Info className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                )}
                <span className="min-w-0 break-words">{zh ? issue.messageZh : issue.messageEn}</span>
              </div>
            ))}
            {preview.hasErrors && (
              <p className="text-[11.5px] font-medium text-red-600 dark:text-red-400">
                {t.diffModal.cannotApplyErrors}
              </p>
            )}
          </div>
        )}

        <DiffViewer files={preview.files} />
      </div>
    </Modal>
  );
}
