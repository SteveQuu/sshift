import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AlertCircle, RefreshCw } from "lucide-react";
import { AppShell } from "@/components/AppShell";
import { DiffConfirmModal } from "@/components/DiffConfirmModal";
import { Toaster } from "@/components/Toaster";
import { Button } from "@/components/ui";
import { ConfigDiffPage } from "@/features/config-diff/ConfigDiffPage";
import { DashboardPage } from "@/features/dashboard/DashboardPage";
import { KeyGenerateDrawer } from "@/features/keys/KeyGenerateDrawer";
import { KeysPage } from "@/features/keys/KeysPage";
import { OnboardingWizard } from "@/features/onboarding/OnboardingWizard";
import {
  buildPrefillFromKey,
  ProfileDrawer,
  type ProfilePrefill,
} from "@/features/profiles/ProfileDrawer";
import { ProfilesPage } from "@/features/profiles/ProfilesPage";
import { ReposPage } from "@/features/repos/ReposPage";
import { SmartCloneModal } from "@/features/repos/SmartCloneModal";
import { RulesPage } from "@/features/rules/RulesPage";
import { SettingsPage } from "@/features/settings/SettingsPage";
import { SshHostsDrawer } from "@/features/ssh-hosts/SshHostsDrawer";
import { resolveLocale } from "@/lib/i18n";
import { useAppStore, useI18n } from "@/stores/appStore";
import { useUpdaterStore } from "@/stores/updaterStore";
import type { KeyPurpose, Profile, SshKeyMeta } from "@/types/models";

export function App() {
  const { zh } = useI18n();
  const page = useAppStore((s) => s.page);
  const showWizard = useAppStore((s) => s.showWizard);
  const showCloneModal = useAppStore((s) => s.showCloneModal);
  const showSshHostsDrawer = useAppStore((s) => s.showSshHostsDrawer);
  const openSshHostsDrawer = useAppStore((s) => s.openSshHostsDrawer);
  const theme = useAppStore((s) => s.settings.theme);
  const language = useAppStore((s) => s.settings.language);
  const autoCheckUpdates = useAppStore((s) => s.settings.autoCheckUpdates);
  const systemLocale = useAppStore((s) => s.systemLocale);
  const checkForUpdates = useUpdaterStore((s) => s.checkForUpdates);
  const startupUpdateCheckedRef = useRef(false);
  const bootstrapped = useAppStore((s) => s.bootstrapped);
  const bootstrapError = useAppStore((s) => s.bootstrapError);
  const loading = useAppStore((s) => s.loading);
  const loadBootstrap = useAppStore((s) => s.loadBootstrap);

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
      void checkForUpdates({ silent: true, zh });
    }, 3000);
    return () => window.clearTimeout(timer);
  }, [bootstrapped, autoCheckUpdates, checkForUpdates, zh]);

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
        <div className="flex h-[60vh] items-center justify-center text-[13px] text-muted-foreground">
          {zh ? "正在读取本机配置..." : "Loading SSHift..."}
        </div>
      );
    }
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
          <ProfilesPage
            onCreateProfile={openCreateProfile}
            onEditProfile={openEditProfile}
          />
        );
      case "keys":
        return (
          <KeysPage
            onOpenGenerate={(defaultPurpose) => openNewKey("", undefined, defaultPurpose)}
            onOpenRotate={openRotateKey}
            onCreateProfileFromKey={openCreateProfileFromKey}
          />
        );
      case "rules":
        return <RulesPage />;
      case "repos":
        return <ReposPage />;
      case "config":
        return <ConfigDiffPage />;
      default:
        return <SettingsPage />;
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
      <AppShell>{pageContent}</AppShell>

      {profileDrawerOpen && (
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
      )}

      {showSshHostsDrawer && (
        <SshHostsDrawer
          onOpenNewHostKey={(cb) => openNewKey("", cb, "ssh_host")}
        />
      )}

      {keyDrawerOpen && (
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
      )}

      {showWizard && <OnboardingWizard />}

      {showCloneModal && <SmartCloneModal />}

      <DiffConfirmModal />
      <Toaster />
    </>
  );
}

export default App;
