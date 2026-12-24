import { Suspense, lazy, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AlertCircle, AlertTriangle, Loader2, RefreshCw } from "lucide-react";
import { AppShell } from "@/components/AppShell";
import { DiffConfirmModal } from "@/components/DiffConfirmModal";
import { Toaster } from "@/components/Toaster";
import { Button, Modal } from "@/components/ui";
import { DashboardPage } from "@/features/dashboard/DashboardPage";
import {
  buildPrefillFromKey,
  type ProfilePrefill,
} from "@/features/profiles/profilePrefill";
import { resolveLocale } from "@/lib/i18n";
import { api } from "@/lib/ipc";
import { isTauriRuntime } from "@/lib/utils";
import { countDraftChanges, useAppStore, useI18n } from "@/stores/appStore";
import { useUpdaterStore } from "@/stores/updaterStore";
import type { KeyPurpose, NavPage, Profile, SshKeyMeta } from "@/types/models";

const ProfilesPage = lazy(() =>
  import("@/features/profiles/ProfilesPage").then((m) => ({ default: m.ProfilesPage })),
);
const KeysPage = lazy(() =>
  import("@/features/keys/KeysPage").then((m) => ({ default: m.KeysPage })),
);
const RulesPage = lazy(() =>
  import("@/features/rules/RulesPage").then((m) => ({ default: m.RulesPage })),
);
const ReposPage = lazy(() =>
  import("@/features/repos/ReposPage").then((m) => ({ default: m.ReposPage })),
);
const ConfigDiffPage = lazy(() =>
  import("@/features/config-diff/ConfigDiffPage").then((m) => ({ default: m.ConfigDiffPage })),
);
const SettingsPage = lazy(() =>
  import("@/features/settings/SettingsPage").then((m) => ({ default: m.SettingsPage })),
);

const ProfileDrawer = lazy(() =>
  import("@/features/profiles/ProfileDrawer").then((m) => ({ default: m.ProfileDrawer })),
);
const SshHostsDrawer = lazy(() =>
  import("@/features/ssh-hosts/SshHostsDrawer").then((m) => ({ default: m.SshHostsDrawer })),
);
const KeyGenerateDrawer = lazy(() =>
  import("@/features/keys/KeyGenerateDrawer").then((m) => ({ default: m.KeyGenerateDrawer })),
);
const OnboardingWizard = lazy(() =>
  import("@/features/onboarding/OnboardingWizard").then((m) => ({ default: m.OnboardingWizard })),
);
const SmartCloneModal = lazy(() =>
  import("@/features/repos/SmartCloneModal").then((m) => ({ default: m.SmartCloneModal })),
);
const CommandPalette = lazy(() =>
  import("@/components/CommandPalette").then((m) => ({ default: m.CommandPalette })),
);

const NAV_SHORTCUT_PAGES: NavPage[] = [
  "dashboard",
  "profiles",
  "keys",
  "rules",
  "repos",
  "config",
  "settings",
];

export function App() {
  const { zh, t } = useI18n();
  const page = useAppStore((s) => s.page);
  const setPage = useAppStore((s) => s.setPage);
  const showWizard = useAppStore((s) => s.showWizard);
  const showCloneModal = useAppStore((s) => s.showCloneModal);
  const showSshHostsDrawer = useAppStore((s) => s.showSshHostsDrawer);
  const openSshHostsDrawer = useAppStore((s) => s.openSshHostsDrawer);
  const theme = useAppStore((s) => s.settings.theme);
  const language = useAppStore((s) => s.settings.language);
  const closeBehavior = useAppStore((s) => s.settings.closeBehavior);
  const autoCheckUpdates = useAppStore((s) => s.settings.autoCheckUpdates);
  const committedConfig = useAppStore((s) => s.committedConfig);
  const draftConfig = useAppStore((s) => s.draftConfig);
  const openDiffPreview = useAppStore((s) => s.openDiffPreview);
  const clearPersistedDraftStorage = useAppStore((s) => s.clearPersistedDraftStorage);
  const health = useAppStore((s) => s.health);
  const systemLocale = useAppStore((s) => s.systemLocale);
  const checkForUpdates = useUpdaterStore((s) => s.checkForUpdates);
  const startupUpdateCheckedRef = useRef(false);
  const bootstrapped = useAppStore((s) => s.bootstrapped);
  const bootstrapError = useAppStore((s) => s.bootstrapError);
  const loading = useAppStore((s) => s.loading);
  const loadBootstrap = useAppStore((s) => s.loadBootstrap);

  const pendingDraftCount = useMemo(
    () => countDraftChanges(committedConfig, draftConfig),
    [committedConfig, draftConfig],
  );
  const [exitConfirmOpen, setExitConfirmOpen] = useState(false);
  const [confirmRefreshOpen, setConfirmRefreshOpen] = useState(false);
  const [commandPaletteOpen, setCommandPaletteOpen] = useState(false);

  // Shared drawers
  const [profileDrawerOpen, setProfileDrawerOpen] = useState(false);
  const [editingProfile, setEditingProfile] = useState<Profile | null>(null);
  const [profilePrefill, setProfilePrefill] = useState<ProfilePrefill | null>(null);

  const [keyDrawerOpen, setKeyDrawerOpen] = useState(false);
  const [keyEmailHint, setKeyEmailHint] = useState("");
  const [keyDefaultPurpose, setKeyDefaultPurpose] = useState<KeyPurpose>("git");
  const [rotateTarget, setRotateTarget] = useState<SshKeyMeta | null>(null);
  const [onKeyCreated, setOnKeyCreated] = useState<
    ((keyId: string, displayPath: string) => void) | null
  >(null);

  useEffect(() => {
    void loadBootstrap();
  }, [loadBootstrap]);

  // Run one discreet background update check shortly after launch when enabled.
  useEffect(() => {
    if (!bootstrapped || !autoCheckUpdates || startupUpdateCheckedRef.current) return;
    const timer = window.setTimeout(() => {
      if (startupUpdateCheckedRef.current) return;
      startupUpdateCheckedRef.current = true;
      const upd = useUpdaterStore.getState();
      if (upd.checkedAt !== null || upd.status !== "idle") return;
      void checkForUpdates({ silent: true, zh });
    }, 3000);
    return () => window.clearTimeout(timer);
  }, [bootstrapped, autoCheckUpdates, checkForUpdates, zh]);

  // Warn when exiting the app with unsaved staged drafts in `closeBehavior === "exit"` mode.
  // (In `closeBehavior === "tray"` mode, staged drafts are automatically persisted in localStorage
  // and restored seamlessly when reopening the window from the tray.)
  useEffect(() => {
    if (!isTauriRuntime() || !bootstrapped) return;
    if (closeBehavior !== "exit" || pendingDraftCount === 0) return;

    let unlisten: (() => void) | null = null;
    let cancelled = false;
    void import("@tauri-apps/api/window")
      .then(({ getCurrentWindow }) =>
        getCurrentWindow().onCloseRequested(async (event) => {
          event.preventDefault();
          const upd = useUpdaterStore.getState();
          if (upd.status === "installing") {
            await api.quitApp().catch(() => {});
            return;
          }
          const st = useAppStore.getState();
          const changes = countDraftChanges(st.committedConfig, st.draftConfig);
          if (st.settings.closeBehavior === "exit" && changes > 0) {
            setExitConfirmOpen(true);
            return;
          }
          await api.quitApp().catch(() => {});
        }),
      )
      .then((fn) => {
        if (cancelled) {
          fn();
        } else {
          unlisten = fn;
        }
      })
      .catch(() => {});

    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [bootstrapped, closeBehavior, pendingDraftCount]);

  // Apply light / dark / system theme (toggle both classes to pair with prefers-color-scheme CSS).
  useEffect(() => {
    const root = document.documentElement;
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const dark = theme === "dark" || (theme === "system" && mq.matches);
      root.classList.toggle("light", !dark);
      root.classList.toggle("dark", dark);
    };
    apply();
    mq.addEventListener("change", apply);
    return () => mq.removeEventListener("change", apply);
  }, [theme]);

  const requestRefresh = useCallback(() => {
    const st = useAppStore.getState();
    if (st.loading) return;
    if (countDraftChanges(st.committedConfig, st.draftConfig) > 0) {
      setConfirmRefreshOpen(true);
    } else {
      void st.loadBootstrap();
    }
  }, []);

  // Global desktop keyboard shortcuts: ⌘/Ctrl+K (Command Palette), ⌘/Ctrl+1..7 (Nav), ⌘/Ctrl+R (Refresh)
  useEffect(() => {
    if (!bootstrapped) return;
    const isMac =
      health?.os === "macos" || (!health && navigator.platform.includes("Mac"));
    const onKeyDown = (e: KeyboardEvent) => {
      const primaryMod = isMac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey;
      if (!primaryMod || e.altKey || e.shiftKey) return;
      const key = e.key.toLowerCase();

      const hasBlockingOverlay = Boolean(
        document.querySelector('[role="dialog"][aria-modal="true"]'),
      );

      if (key === "k") {
        if (commandPaletteOpen) {
          e.preventDefault();
          setCommandPaletteOpen(false);
          return;
        }
        if (hasBlockingOverlay) return;
        e.preventDefault();
        setCommandPaletteOpen(true);
        return;
      }

      if (hasBlockingOverlay) return;

      if (key === "r") {
        e.preventDefault();
        requestRefresh();
        return;
      }

      if (key >= "1" && key <= "7") {
        const idx = Number(key) - 1;
        const target = NAV_SHORTCUT_PAGES[idx];
        if (target) {
          e.preventDefault();
          setPage(target);
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [bootstrapped, health, commandPaletteOpen, requestRefresh, setPage]);

  // Apply document lang
  useEffect(() => {
    const loc = resolveLocale(language, systemLocale);
    document.documentElement.lang = loc === "zh" ? "zh-CN" : "en";
  }, [language, systemLocale]);

  const openCreateProfile = useCallback(() => {
    setEditingProfile(null);
    setProfilePrefill(null);
    setProfileDrawerOpen(true);
  }, []);

  const openCreateProfileWithPrefill = useCallback((prefill: ProfilePrefill) => {
    setEditingProfile(null);
    setProfilePrefill(prefill);
    setProfileDrawerOpen(true);
  }, []);

  const openCreateProfileFromKey = useCallback(
    (key: SshKeyMeta) => {
      openCreateProfileWithPrefill(buildPrefillFromKey(key));
    },
    [openCreateProfileWithPrefill],
  );

  const openEditProfile = useCallback((profile: Profile) => {
    setEditingProfile(profile);
    setProfilePrefill(null);
    setProfileDrawerOpen(true);
  }, []);

  const openNewKey = useCallback(
    (
      emailHint = "",
      cb?: (keyId: string, displayPath: string) => void,
      defaultPurpose: KeyPurpose = "git",
    ) => {
      setRotateTarget(null);
      setKeyEmailHint(emailHint);
      setKeyDefaultPurpose(defaultPurpose);
      setOnKeyCreated(() => cb ?? null);
      setKeyDrawerOpen(true);
    },
    [],
  );

  const openRotateKey = useCallback((key: SshKeyMeta) => {
    setRotateTarget(key);
    setKeyEmailHint(key.comment || "");
    setKeyDefaultPurpose(
      key.declaredPurpose ??
        (key.hostReferences.length > 0 && key.referencedBy.length === 0 ? "ssh_host" : "git"),
    );
    setOnKeyCreated(null);
    setKeyDrawerOpen(true);
  }, []);

  const pageContent = useMemo(() => {
    if (!bootstrapped) {
      if (bootstrapError) {
        return (
          <div className="flex h-[60vh] flex-col items-center justify-center gap-3 px-6 text-center">
            <AlertCircle className="h-6 w-6 text-red-500" />
            <p className="text-[14px] font-semibold text-foreground">
              {zh ? "初始化读取本机配置失败" : "Failed to initialize SSHift"}
            </p>
            <p className="max-w-md text-[12px] text-muted-foreground break-words">
              {bootstrapError}
            </p>
            <Button
              variant="outline"
              size="sm"
              disabled={loading}
              onClick={() => void loadBootstrap()}
            >
              <RefreshCw className="h-3.5 w-3.5" />
              {zh ? "重试加载" : "Retry"}
            </Button>
          </div>
        );
      }
      return (
        <div className="flex h-[60vh] flex-col items-center justify-center gap-2.5 text-[13px] text-muted-foreground">
          <Loader2 className="h-5 w-5 animate-spin text-muted-foreground/80" />
          <span>{zh ? "正在读取本机配置..." : "Loading SSHift..."}</span>
        </div>
      );
    }
    const pageFallback = (
      <div className="flex h-[50vh] items-center justify-center text-muted-foreground">
        <Loader2 className="h-4 w-4 animate-spin opacity-70" />
      </div>
    );
    switch (page) {
      case "dashboard":
        return (
          <DashboardPage
            onQuickNewProfile={openCreateProfile}
            onEditProfile={openEditProfile}
          />
        );
      case "profiles":
        return (
          <Suspense fallback={pageFallback}>
            <ProfilesPage
              onCreateProfile={openCreateProfile}
              onEditProfile={openEditProfile}
            />
          </Suspense>
        );
      case "keys":
        return (
          <Suspense fallback={pageFallback}>
            <KeysPage
              onOpenGenerate={(defaultPurpose) => openNewKey("", undefined, defaultPurpose)}
              onOpenRotate={openRotateKey}
              onCreateProfileFromKey={openCreateProfileFromKey}
            />
          </Suspense>
        );
      case "rules":
        return (
          <Suspense fallback={pageFallback}>
            <RulesPage />
          </Suspense>
        );
      case "repos":
        return (
          <Suspense fallback={pageFallback}>
            <ReposPage />
          </Suspense>
        );
      case "config":
        return (
          <Suspense fallback={pageFallback}>
            <ConfigDiffPage />
          </Suspense>
        );
      default:
        return (
          <Suspense fallback={pageFallback}>
            <SettingsPage />
          </Suspense>
        );
    }
  }, [
    bootstrapped,
    bootstrapError,
    zh,
    loading,
    loadBootstrap,
    page,
    openCreateProfile,
    openEditProfile,
    openNewKey,
    openRotateKey,
    openCreateProfileFromKey,
  ]);

  return (
    <>
      <AppShell
        onOpenCommandPalette={bootstrapped ? () => setCommandPaletteOpen(true) : undefined}
        onRequestRefresh={requestRefresh}
      >
        {pageContent}
      </AppShell>

      {commandPaletteOpen && (
        <Suspense fallback={null}>
          <CommandPalette
            open={commandPaletteOpen}
            onClose={() => setCommandPaletteOpen(false)}
            onCreateProfile={openCreateProfile}
            onNewKey={() => openNewKey("", undefined, "git")}
            onTriggerRefresh={requestRefresh}
          />
        </Suspense>
      )}

      {profileDrawerOpen && (
        <Suspense fallback={null}>
          <ProfileDrawer
            open={profileDrawerOpen}
            initialProfile={editingProfile}
            prefill={profilePrefill}
            onClose={() => {
              setProfileDrawerOpen(false);
              setEditingProfile(null);
              setProfilePrefill(null);
            }}
            onOpenNewKeyModal={(emailHint, cb) => openNewKey(emailHint, cb, "git")}
          />
        </Suspense>
      )}

      {showSshHostsDrawer && (
        <Suspense fallback={null}>
          <SshHostsDrawer
            onOpenNewHostKey={(cb) => openNewKey("", cb, "ssh_host")}
          />
        </Suspense>
      )}

      {keyDrawerOpen && (
        <Suspense fallback={null}>
          <KeyGenerateDrawer
            open={keyDrawerOpen}
            onClose={() => {
              setKeyDrawerOpen(false);
              setOnKeyCreated(null);
            }}
            emailHint={keyEmailHint}
            defaultPurpose={keyDefaultPurpose}
            rotateTarget={rotateTarget}
            onGenerated={(created) => {
              onKeyCreated?.(created.id, created.displayPath);
              setOnKeyCreated(null);
            }}
            onCreateProfileWithKey={onKeyCreated ? undefined : openCreateProfileWithPrefill}
            onCreateHostWithKey={
              onKeyCreated
                ? undefined
                : (prefill) => openSshHostsDrawer({ createWithKey: prefill })
            }
          />
        </Suspense>
      )}

      {showWizard && (
        <Suspense fallback={null}>
          <OnboardingWizard />
        </Suspense>
      )}

      {showCloneModal && (
        <Suspense fallback={null}>
          <SmartCloneModal />
        </Suspense>
      )}

      <DiffConfirmModal />

      <Modal
        open={exitConfirmOpen}
        onClose={() => setExitConfirmOpen(false)}
        widthClass="max-w-md"
        title={zh ? "存在未应用的草稿变更" : "Unapplied Draft Changes"}
        subtitle={
          zh
            ? `当前有 ${pendingDraftCount} 项暂存变更尚未写入磁盘配置。`
            : `You have ${pendingDraftCount} staged change(s) not yet written to disk.`
        }
        footer={
          <div className="flex w-full flex-wrap items-center justify-between gap-2">
            <Button
              variant="destructive"
              size="sm"
              onClick={async () => {
                setExitConfirmOpen(false);
                clearPersistedDraftStorage();
                await api.quitApp().catch(() => {});
              }}
            >
              {zh ? "放弃草稿并退出" : "Discard & Exit"}
            </Button>
            <div className="flex items-center gap-2">
              <Button variant="ghost" size="sm" onClick={() => setExitConfirmOpen(false)}>
                {zh ? "取消" : "Cancel"}
              </Button>
              <Button
                variant="default"
                size="sm"
                onClick={() => {
                  setExitConfirmOpen(false);
                  void openDiffPreview({
                    onApplied: () => {
                      void api.quitApp().catch(() => {});
                    },
                  });
                }}
              >
                {zh ? "预览并应用后退出" : "Review & Apply"}
              </Button>
            </div>
          </div>
        }
      >
        <div className="flex items-start gap-2.5 text-[12.5px] text-muted-foreground">
          <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-500" />
          <p>
            {zh
              ? "你可以先预览 Diff 并写入 ~/.ssh/config 与 ~/.gitconfig 后退出，或者放弃这些未应用的草稿直接退出。"
              : "You can review the Diff and apply these changes to ~/.ssh/config & ~/.gitconfig before exiting, or discard the draft and exit now."}
          </p>
        </div>
      </Modal>

      <Modal
        open={confirmRefreshOpen}
        onClose={() => setConfirmRefreshOpen(false)}
        title={zh ? "存在未应用的草稿变更" : "Unsaved draft changes"}
        widthClass="max-w-md"
        footer={
          <>
            <Button variant="outline" onClick={() => setConfirmRefreshOpen(false)}>
              {t.common.cancel}
            </Button>
            <div className="flex flex-wrap items-center gap-2">
              <Button
                variant="outline"
                onClick={() => {
                  setConfirmRefreshOpen(false);
                  void loadBootstrap({ preserveDraft: true });
                }}
              >
                {zh ? "保留草稿刷新" : "Keep draft"}
              </Button>
              <Button
                variant="destructive"
                onClick={() => {
                  setConfirmRefreshOpen(false);
                  void loadBootstrap();
                }}
              >
                {zh ? "放弃草稿重载" : "Discard & reload"}
              </Button>
            </div>
          </>
        }
      >
        <p className="text-[12.5px] leading-relaxed text-muted-foreground">
          {zh
            ? `当前还有 ${pendingDraftCount} 项暂存变更尚未写入配置文件。直接重载会丢弃这些草稿，请选择处理方式。`
            : `You have ${pendingDraftCount} staged draft change(s). Choose whether to preserve your draft or discard it when reloading from disk.`}
        </p>
      </Modal>

      <Toaster />
    </>
  );
}

export default App;
