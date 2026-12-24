import { getVersion } from "@tauri-apps/api/app";
import { relaunch } from "@tauri-apps/plugin-process";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { create } from "zustand";
import { api } from "@/lib/ipc";
import { isTauriRuntime } from "@/lib/utils";

export const RELEASES_URL = "https://github.com/SteveQuu/sshift/releases";

export type UpdateStatus =
  | "idle"
  | "checking"
  | "up_to_date"
  | "available"
  | "downloading"
  | "installing"
  | "error";

export type UpdateErrorPhase = "check" | "download" | "install" | null;

interface UpdaterStoreState {
  currentVersion: string | null;
  configured: boolean | null;
  status: UpdateStatus;
  availableVersion: string | null;
  releaseNotes: string;
  releaseDate: string | null;
  downloadedBytes: number;
  totalBytes: number | null;
  checkedAt: string | null;
  errorMessage: string | null;
  errorPhase: UpdateErrorPhase;
  hasPendingUpdate: boolean;

  initMeta: () => Promise<void>;
  checkForUpdates: (opts?: { silent?: boolean; zh?: boolean }) => Promise<void>;
  installUpdate: (opts?: { zh?: boolean }) => Promise<void>;
}

let pendingUpdate: Update | null = null;
let metaPromise: Promise<void> | null = null;
let checkInFlightPromise: Promise<void> | null = null;
let checkInFlightSilent = false;
let checkInFlightZh = true;
let checkSeq = 0;

function formatUpdaterError(err: unknown, zh: boolean): string {
  const raw =
    err instanceof Error ? err.message : typeof err === "string" ? err : String(err);
  const lower = raw.toLowerCase();
  if (lower.includes("404") || lower.includes("valid release json") || lower.includes("not found")) {
    return zh
      ? "暂未找到已发布的更新清单（请确认 GitHub Release 已正式发布且包含 latest.json）"
      : "No published update manifest found yet (make sure the GitHub Release is published with latest.json).";
  }
  if (lower.includes("signature") || lower.includes("pubkey") || lower.includes("minisign")) {
    return zh
      ? `更新签名校验失败：${raw}`
      : `Update signature verification failed: ${raw}`;
  }
  if (
    lower.includes("error sending request") ||
    lower.includes("timed out") ||
    lower.includes("timeout") ||
    lower.includes("network") ||
    lower.includes("dns") ||
    lower.includes("connect")
  ) {
    return zh
      ? "连接 GitHub 失败，请检查网络或代理后重试"
      : "Could not reach GitHub. Check your network or proxy and try again.";
  }
  return raw;
}

async function releasePendingUpdate() {
  const prev = pendingUpdate;
  pendingUpdate = null;
  if (prev) {
    await prev.close().catch(() => {});
  }
}

export const useUpdaterStore = create<UpdaterStoreState>((set, get) => ({
  currentVersion: null,
  configured: null,
  status: "idle",
  availableVersion: null,
  releaseNotes: "",
  releaseDate: null,
  downloadedBytes: 0,
  totalBytes: null,
  checkedAt: null,
  errorMessage: null,
  errorPhase: null,
  hasPendingUpdate: false,

  initMeta: async () => {
    if (get().currentVersion !== null && get().configured !== null) return;
    if (metaPromise) return metaPromise;
    metaPromise = (async () => {
      if (!isTauriRuntime()) {
        set({ currentVersion: __APP_VERSION__, configured: false });
        return;
      }
      const [ver, configured] = await Promise.all([
        getVersion().catch(() => __APP_VERSION__),
        api.isUpdaterConfigured().catch(() => false),
      ]);
      set({ currentVersion: ver, configured });
    })().finally(() => {
      metaPromise = null;
    });
    return metaPromise;
  },

  checkForUpdates: (opts) => {
    if (checkInFlightPromise) {
      if (opts?.silent === false) checkInFlightSilent = false;
      if (opts?.zh !== undefined) checkInFlightZh = opts.zh;
      return checkInFlightPromise;
    }
    const cur = get().status;
    if (cur === "checking" || cur === "downloading" || cur === "installing") {
      return Promise.resolve();
    }

    checkInFlightSilent = opts?.silent ?? false;
    checkInFlightZh = opts?.zh ?? true;
    const seq = ++checkSeq;

    const promise = (async () => {
      await get().initMeta();
      if (seq !== checkSeq) return;
      const afterMeta = get().status;
      if (afterMeta === "downloading" || afterMeta === "installing") return;

      if (!isTauriRuntime()) {
        if (!checkInFlightSilent) {
          set({
            status: "error",
            errorPhase: "check",
            errorMessage: checkInFlightZh
              ? "浏览器预览模式不支持应用内更新，请在桌面端中使用"
              : "In-app updates are only available in the desktop app.",
          });
        }
        return;
      }

      if (!get().configured) {
        if (!checkInFlightSilent) {
          set({
            status: "idle",
            errorPhase: null,
            errorMessage: checkInFlightZh
              ? "尚未在打包配置中填入更新公钥（plugins.updater.pubkey），暂不可在线检查"
              : "Updater public key (plugins.updater.pubkey) is not configured in this build.",
          });
        }
        return;
      }

      set({ status: "checking", errorMessage: null, errorPhase: null });
      try {
        const update = await check({ timeout: 15_000 });
        if (seq !== checkSeq) {
          if (update) {
            await update.close().catch(() => {});
          }
          return;
        }
        const checkedAt = new Date().toISOString();
        if (update) {
          await releasePendingUpdate();
          if (seq !== checkSeq) {
            await update.close().catch(() => {});
            return;
          }
          pendingUpdate = update;
          set({
            status: "available",
            availableVersion: update.version,
            releaseNotes: (update.body ?? "").trim(),
            releaseDate: update.date ?? null,
            downloadedBytes: 0,
            totalBytes: null,
            checkedAt,
            errorMessage: null,
            errorPhase: null,
            hasPendingUpdate: true,
          });
        } else {
          await releasePendingUpdate();
          if (seq !== checkSeq) return;
          set({
            status: "up_to_date",
            availableVersion: null,
            releaseNotes: "",
            releaseDate: null,
            checkedAt,
            errorMessage: null,
            errorPhase: null,
            hasPendingUpdate: false,
          });
        }
      } catch (err) {
        if (seq !== checkSeq) return;
        if (checkInFlightSilent) {
          set({
            status: pendingUpdate ? "available" : "idle",
            hasPendingUpdate: Boolean(pendingUpdate),
          });
        } else {
          set({
            status: "error",
            errorPhase: "check",
            errorMessage: formatUpdaterError(err, checkInFlightZh),
            hasPendingUpdate: Boolean(pendingUpdate),
          });
        }
      }
    })().finally(() => {
      if (checkInFlightPromise === promise) {
        checkInFlightPromise = null;
      }
    });

    checkInFlightPromise = promise;
    return promise;
  },

  installUpdate: async (opts) => {
    const zh = opts?.zh ?? true;
    const update = pendingUpdate;
    if (!update) {
      await get().checkForUpdates({ silent: false, zh });
      return;
    }
    const cur = get().status;
    if (cur === "downloading" || cur === "installing") return;
    checkSeq++;
    checkInFlightPromise = null;

    set({
      status: "downloading",
      downloadedBytes: 0,
      totalBytes: null,
      errorMessage: null,
      errorPhase: null,
    });
    let phase: "download" | "install" = "download";
    try {
      await update.download((event) => {
        if (event.event === "Started") {
          set({
            downloadedBytes: 0,
            totalBytes: event.data.contentLength ?? null,
          });
        } else if (event.event === "Progress") {
          set((state) => ({
            downloadedBytes: state.downloadedBytes + event.data.chunkLength,
          }));
        }
      });

      phase = "install";
      set({ status: "installing" });
      // Prevent minimize-to-tray CloseRequested handler from blocking restart during upgrade.
      await api.setUpdateRestartPending(true);
      await update.install();
      await releasePendingUpdate();
      set({ hasPendingUpdate: false });
      await relaunch();
    } catch (err) {
      await api.setUpdateRestartPending(false).catch(() => {});
      set({
        status: "error",
        errorPhase: phase,
        errorMessage: formatUpdaterError(err, zh),
        hasPendingUpdate: Boolean(pendingUpdate),
      });
    }
  },
}));
