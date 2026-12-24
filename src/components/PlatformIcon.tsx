import { Server } from "lucide-react";
import sshiftIconUrl from "@/assets/sshift-icon.png";
import { cn } from "@/lib/utils";
import { useI18n } from "@/stores/appStore";
import type { PlatformKind } from "@/types/models";

/** High-DPI SSHift app icon matching the desktop bundle (.icns / .ico). */
export function SshiftLogo({
  size = 22,
  className,
}: {
  size?: number;
  className?: string;
}) {
  return (
    <img
      src={sshiftIconUrl}
      width={size}
      height={size}
      alt="SSHift"
      draggable={false}
      className={cn("shrink-0 select-none object-contain", className)}
    />
  );
}

/** Authentic monochrome platform vector marks. */
export function PlatformIcon({
  platform,
  className = "h-3.5 w-3.5",
}: {
  platform: PlatformKind;
  className?: string;
}) {
  switch (platform) {
    case "github":
      return (
        <svg viewBox="0 0 16 16" fill="currentColor" className={className} aria-hidden="true">
          <path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.013 8.013 0 0 0 16 8c0-4.42-3.58-8-8-8Z" />
        </svg>
      );
    case "gitlab":
      return (
        <svg viewBox="0 0 16 16" fill="currentColor" className={className} aria-hidden="true">
          <path d="m15.734 6.1-.022-.058L13.534.358a.57.57 0 0 0-.563-.356.6.6 0 0 0-.328.122.6.6 0 0 0-.193.294l-1.47 4.499H5.025l-1.47-4.5A.572.572 0 0 0 2.47.358L.289 6.04l-.022.057A4.044 4.044 0 0 0 1.61 10.77l.007.006.02.014 3.318 2.485 1.64 1.242 1 .755a.67.67 0 0 0 .814 0l1-.755 1.64-1.242 3.338-2.5.009-.007a4.046 4.046 0 0 0 1.34-4.668Z" />
        </svg>
      );
    case "gitee":
      return (
        <svg viewBox="0 0 16 16" fill="currentColor" className={className} aria-hidden="true">
          <path d="M8 0a8 8 0 1 0 0 16A8 8 0 0 0 8 0Zm3.92 7.11H7.56a.44.44 0 0 0-.44.44v1.11c0 .24.2.44.44.44h2.58a.44.44 0 0 1 .44.44v.22a1.33 1.33 0 0 1-1.33 1.33H5.56a.44.44 0 0 1-.44-.44V6.44a1.33 1.33 0 0 1 1.33-1.33h5.47c.24 0 .44-.2.44-.44V3.56a.44.44 0 0 0-.44-.44H6.44A3.33 3.33 0 0 0 3.11 6.44v5.47c0 .24.2.44.44.44h5.92a2.89 2.89 0 0 0 2.89-2.89V7.56a.44.44 0 0 0-.44-.45Z" />
        </svg>
      );
    case "bitbucket":
      return (
        <svg viewBox="0 0 16 16" fill="currentColor" className={className} aria-hidden="true">
          <path d="M.778 1.213a.768.768 0 0 0-.768.892l1.977 12.01c.07.417.43.726.854.733h10.42a.768.768 0 0 0 .768-.645l1.962-12.098a.768.768 0 0 0-.768-.892H.778Zm8.878 9.076H6.38l-.886-4.63h5.027l-.865 4.63Z" />
        </svg>
      );
    default:
      return <Server className={className} />;
  }
}

export function PlatformBadge({
  platform,
  className,
}: {
  platform: PlatformKind;
  className?: string;
}) {
  const { zh } = useI18n();
  const labels: Record<PlatformKind, string> = {
    github: "GitHub",
    gitlab: "GitLab",
    gitee: "Gitee",
    bitbucket: "Bitbucket",
    custom: zh ? "自建服务器" : "Self-Hosted",
  };
  return (
    <span
      className={cn(
        "inline-flex items-center gap-1 rounded-[5px] border border-border bg-muted px-1.5 py-[2px] text-[10.5px] font-medium text-muted-foreground leading-none",
        className,
      )}
    >
      <PlatformIcon platform={platform} className="h-[11px] w-[11px] opacity-80" />
      <span>{labels[platform]}</span>
    </span>
  );
}
