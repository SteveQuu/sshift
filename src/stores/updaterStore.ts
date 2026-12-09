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

  initMeta: () => Promise<void>;
  checkForUpdates: (opts?: { silent?: boolean; zh?: boolean }) => Promise<void>;
  installUpdate: (opts?: { zh?: boolean }) => Promise<void>;
}

let pendingUpdate: Update | null = null;
let metaPromise: Promise<void> | null = null;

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

  initMeta: async () => {
    if (get().currentVersion !== null && get().configured !== null) return;
    if (metaPromise) return metaPromise;
    metaPromise = (async () => {
      if (!isTauriRuntime()) {
        set({ currentVersion: "0.1.0", configured: false });
        return;
      }
      const [ver, configured] = await Promise.all([
        getVersion().catch(() => "0.1.0"),
        api.isUpdaterConfigured().catch(() => false),
      ]);
      set({ currentVersion: ver, configured });
    })().finally(() => {
      metaPromise = null;
    });
    return metaPromise;
  },

  checkForUpdates: async (opts) => {
    const silent = opts?.silent ?? false;
    const zh = opts?.zh ?? true;
    const cur = get().status;
    if (cur === "checking" || cur === "downloading" || cur === "installing") return;

    await get().initMeta();

    if (!isTauriRuntime()) {
      if (!silent) {
        set({
          status: "error",
          errorMessage: zh
            ? "浏览器预览模式不支持应用内更新，请在桌面端中使用"
            : "In-app updates are only available in the desktop app.",
        });
      }
      return;
    }

    if (!get().configured) {
      if (!silent) {
        set({
          status: "idle",
          errorMessage: zh
            ? "尚未在打包配置中填入更新公钥（plugins.updater.pubkey），暂不可在线检查"
            : "Updater public key (plugins.updater.pubkey) is not configured in this build.",
        });
      }
      return;
    }

    set({ status: "checking", errorMessage: null });
    try {
      const update = await check();
      const checkedAt = new Date().toISOString();
      if (update) {
        await releasePendingUpdate();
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
        });
      } else {
        await releasePendingUpdate();
        set({
          status: "up_to_date",
          availableVersion: null,
          releaseNotes: "",
          releaseDate: null,
          checkedAt,
          errorMessage: null,
        });
      }
    } catch (err) {
      if (silent) {
        set({
          status: pendingUpdate ? "available" : "idle",
        });
      } else {
        set({
          status: "error",
          errorMessage: formatUpdaterError(err, zh),
        });
      }
    }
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

    set({
      status: "downloading",
      downloadedBytes: 0,
      totalBytes: null,
      errorMessage: null,
    });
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

      set({ status: "installing" });
      // Prevent minimize-to-tray CloseRequested handler from blocking restart during upgrade.
      await api.setUpdateRestartPending(true);
      await update.install();
      await releasePendingUpdate();
      await relaunch();
    } catch (err) {
      await api.setUpdateRestartPending(false).catch(() => {});
      set({
        status: "error",
        errorMessage: formatUpdaterError(err, zh),
      });
    }
  },
}));
