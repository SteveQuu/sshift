import * as React from "react";
import { createPortal } from "react-dom";
import * as Dialog from "@radix-ui/react-dialog";
import * as SwitchPrimitive from "@radix-ui/react-switch";
import { cva, type VariantProps } from "class-variance-authority";
import { ChevronDown, HelpCircle, X } from "lucide-react";
import { cn } from "@/lib/utils";

const overlayEscapeStack: symbol[] = [];
const dialogFocusStack: Array<{
  id: symbol;
  contentRef: React.RefObject<HTMLDivElement | null>;
}> = [];

const FOCUSABLE_SELECTOR = [
  "a[href]",
  "area[href]",
  "button:not([disabled])",
  'input:not([disabled]):not([type="hidden"])',
  "select:not([disabled])",
  "textarea:not([disabled])",
  "iframe",
  '[tabindex]:not([tabindex="-1"])',
  '[contenteditable="true"]',
].join(",");

function getFocusableElements(container: HTMLElement): HTMLElement[] {
  const nodes = Array.from(container.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR));
  return nodes.filter((el) => {
    if (el.getAttribute("aria-hidden") === "true") return false;
    if (el.tabIndex < 0) return false;
    const style = window.getComputedStyle(el);
    if (style.display === "none" || style.visibility === "hidden") return false;
    return el.getClientRects().length > 0;
  });
}

function getCloseAriaLabel(): string {
  if (typeof document !== "undefined" && document.documentElement.lang.toLowerCase().startsWith("zh")) {
    return "关闭";
  }
  return "Close";
}

function getInfoAriaLabel(): string {
  if (typeof document !== "undefined" && document.documentElement.lang.toLowerCase().startsWith("zh")) {
    return "说明";
  }
  return "Info";
}

/** Registers an active overlay so pressing Escape only reacts on the topmost one. */
export function useTopOverlayEscape(open: boolean, onClose?: () => void) {
  const onCloseRef = React.useRef(onClose);
  onCloseRef.current = onClose;

  React.useEffect(() => {
    if (!open) return;
    const id = Symbol("overlay");
    overlayEscapeStack.push(id);
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (overlayEscapeStack[overlayEscapeStack.length - 1] !== id) return;
      if (e.defaultPrevented) return;
      const target = e.target as HTMLElement | null;
      if (target?.dataset.escapeHandled === "true") return;
      e.preventDefault();
      e.stopImmediatePropagation();
      onCloseRef.current?.();
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      const idx = overlayEscapeStack.lastIndexOf(id);
      if (idx !== -1) overlayEscapeStack.splice(idx, 1);
    };
  }, [open]);
}

/** Traps keyboard Tab/focus inside the topmost open Drawer/Modal and restores focus on close. */
function useDialogFocusTrap(
  open: boolean,
  contentRef: React.RefObject<HTMLDivElement | null>,
) {
  React.useEffect(() => {
    if (!open) return;
    const id = Symbol("dialog-focus");
    const previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    dialogFocusStack.push({ id, contentRef });

    const isTopDialog = () =>
      dialogFocusStack[dialogFocusStack.length - 1]?.id === id;

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Tab" || !isTopDialog()) return;
      const container = contentRef.current;
      if (!container) return;
      const focusables = getFocusableElements(container);
      if (focusables.length === 0) {
        e.preventDefault();
        container.focus({ preventScroll: true });
        return;
      }
      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      const active = document.activeElement as HTMLElement | null;
      const inside = Boolean(active && container.contains(active));

      if (e.shiftKey) {
        if (!inside || active === first || active === container) {
          e.preventDefault();
          last.focus({ preventScroll: true });
        }
      } else {
        if (!inside || active === last) {
          e.preventDefault();
          first.focus({ preventScroll: true });
        }
      }
    };

    const onFocusIn = (e: FocusEvent) => {
      if (!isTopDialog()) return;
      const container = contentRef.current;
      if (!container) return;
      const target = e.target as HTMLElement | null;
      if (!target || container.contains(target)) return;
      // Allow interacting with portaled floating menus/tooltips/toasts above the dialog
      if (target.closest("[data-sshift-floating], [role='menu'], [role='tooltip']")) return;
      const focusables = getFocusableElements(container);
      (focusables[0] ?? container).focus({ preventScroll: true });
    };

    window.addEventListener("keydown", onKeyDown, true);
    document.addEventListener("focusin", onFocusIn, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      document.removeEventListener("focusin", onFocusIn, true);
      const idx = dialogFocusStack.findIndex((entry) => entry.id === id);
      if (idx !== -1) dialogFocusStack.splice(idx, 1);
      window.requestAnimationFrame(() => {
        const liveTopEl =
          dialogFocusStack[dialogFocusStack.length - 1]?.contentRef.current ?? null;
        if (
          liveTopEl &&
          document.activeElement instanceof HTMLElement &&
          liveTopEl.contains(document.activeElement)
        ) {
          return;
        }
        if (previouslyFocused && previouslyFocused.isConnected) {
          if (!liveTopEl || liveTopEl.contains(previouslyFocused)) {
            previouslyFocused.focus({ preventScroll: true });
            return;
          }
        }
        if (liveTopEl && liveTopEl.isConnected) {
          const focusables = getFocusableElements(liveTopEl);
          (focusables[0] ?? liveTopEl).focus({ preventScroll: true });
        }
      });
    };
  }, [open, contentRef]);
}

function handleDialogOpenAutoFocus(
  e: Event,
  contentEl: HTMLDivElement | null,
) {
  if (!contentEl) return;
  const active = document.activeElement;
  // Preserve React autoFocus (which already focused an input inside contentEl during mount)
  if (active instanceof HTMLElement && active !== contentEl && contentEl.contains(active)) {
    e.preventDefault();
    return;
  }
  // Honor explicit [autofocus] / [data-autofocus] descendants if present
  const autoTarget = contentEl.querySelector<HTMLElement>("[autofocus], [data-autofocus]");
  if (autoTarget) {
    e.preventDefault();
    autoTarget.focus({ preventScroll: true });
    return;
  }
  e.preventDefault();
  contentEl.focus({ preventScroll: true });
}

const buttonVariants = cva(
  "inline-flex items-center justify-center gap-1.5 whitespace-nowrap rounded-[7px] text-[12.5px] font-medium tracking-[-0.005em] transition-all duration-120 enabled:active:scale-[0.985] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-40 cursor-pointer select-none",
  {
    variants: {
      variant: {
        default: "bg-primary text-primary-foreground surface-primary enabled:hover:opacity-[0.92]",
        secondary: "bg-secondary text-secondary-foreground enabled:hover:bg-accent",
        outline:
          "border border-border bg-card text-foreground surface-control enabled:hover:bg-accent/70 enabled:hover:border-input",
        ghost: "text-muted-foreground enabled:hover:bg-accent enabled:hover:text-foreground",
        destructive:
          "bg-destructive text-destructive-foreground surface-primary enabled:hover:opacity-[0.92]",
        subtle:
          "border border-border bg-muted text-foreground enabled:hover:bg-accent enabled:hover:border-input",
      },
      size: {
        default: "h-[30px] px-3",
        sm: "h-[27px] px-2.5 text-[12px]",
        xs: "h-[24px] px-2 text-[11.5px] rounded-[6px]",
        lg: "h-[34px] px-4 text-[13px]",
        icon: "h-[30px] w-[30px]",
        "icon-sm": "h-[26px] w-[26px] rounded-[6px]",
      },
    },
    defaultVariants: {
      variant: "default",
      size: "default",
    },
  },
);

export interface ButtonProps
  extends React.ButtonHTMLAttributes<HTMLButtonElement>,
    VariantProps<typeof buttonVariants> {}

export const Button = React.forwardRef<HTMLButtonElement, ButtonProps>(
  ({ className, variant, size, type = "button", ...props }, ref) => (
    <button
      ref={ref}
      type={type}
      className={cn(buttonVariants({ variant, size, className }))}
      {...props}
    />
  ),
);
Button.displayName = "Button";

const badgeVariants = cva(
  "inline-flex items-center gap-1 rounded-full border px-2 py-[2px] text-[10.5px] font-medium leading-tight whitespace-nowrap tabular-nums",
  {
    variants: {
      variant: {
        default: "border-transparent bg-secondary text-secondary-foreground",
        outline: "border-border bg-transparent text-muted-foreground",
        success:
          "border-emerald-600/20 bg-emerald-500/[0.09] text-emerald-700 dark:border-emerald-400/20 dark:bg-emerald-400/[0.11] dark:text-emerald-300",
        warning:
          "border-amber-600/22 bg-amber-500/[0.1] text-amber-800 dark:border-amber-400/22 dark:bg-amber-400/[0.11] dark:text-amber-300",
        destructive:
          "border-red-600/22 bg-red-500/[0.09] text-red-700 dark:border-red-400/22 dark:bg-red-400/[0.11] dark:text-red-300",
        info: "border-sky-600/20 bg-sky-500/[0.09] text-sky-700 dark:border-sky-400/22 dark:bg-sky-400/[0.11] dark:text-sky-300",
      },
    },
    defaultVariants: {
      variant: "default",
    },
  },
);

export interface BadgeProps
  extends React.HTMLAttributes<HTMLSpanElement>,
    VariantProps<typeof badgeVariants> {}

export function Badge({ className, variant, ...props }: BadgeProps) {
  return <span className={cn(badgeVariants({ variant, className }))} {...props} />;
}

/** Crisp indicator dot with subtle ambient halo glow. */
export function StatusDot({
  tone = "neutral",
  pulse = false,
  className,
}: {
  tone?: "success" | "warning" | "danger" | "neutral";
  pulse?: boolean;
  className?: string;
}) {
  return (
    <span
      className={cn(
        "inline-block h-[7px] w-[7px] shrink-0 rounded-full",
        tone === "success" &&
          "bg-emerald-500 shadow-[0_0_0_2.5px_rgba(16,185,129,0.18)]",
        tone === "warning" &&
          "bg-amber-500 shadow-[0_0_0_2.5px_rgba(245,158,11,0.2)]",
        tone === "danger" &&
          "bg-red-500 shadow-[0_0_0_2.5px_rgba(239,68,68,0.2)]",
        tone === "neutral" &&
          "bg-zinc-400 dark:bg-zinc-500 shadow-[0_0_0_2px_rgba(113,113,122,0.16)]",
        pulse && "animate-pulse",
        className,
      )}
    />
  );
}

/** Native macOS / Linear tactile Segmented Control (recessed groove + elevated thumb). */
export function SegmentedControl<T extends string>({
  value,
  onChange,
  options,
  size = "default",
  disabled,
  className,
  fullWidth = false,
}: {
  value: T;
  onChange: (next: T) => void;
  options: Array<{
    value: T;
    label: string;
    icon?: React.ComponentType<{ className?: string }>;
    badge?: number | string;
  }>;
  size?: "sm" | "default";
  disabled?: boolean;
  className?: string;
  fullWidth?: boolean;
}) {
  const itemRefs = React.useRef<Array<HTMLButtonElement | null>>([]);
  const activeIndex = options.findIndex((opt) => opt.value === value);

  return (
    <div
      role="radiogroup"
      className={cn(
        "inline-flex items-center rounded-[8px] bg-track p-[2.5px] select-none border border-black/[0.03] dark:border-white/[0.04]",
        fullWidth && "flex w-full",
        disabled && "opacity-50 cursor-not-allowed",
        className,
      )}
    >
      {options.map((opt, index) => {
        const Icon = opt.icon;
        const active = opt.value === value;
        const isTabStop = active || (activeIndex === -1 && index === 0);
        return (
          <button
            key={opt.value}
            ref={(el) => {
              itemRefs.current[index] = el;
            }}
            role="radio"
            type="button"
            disabled={disabled}
            aria-checked={active}
            tabIndex={disabled ? -1 : isTabStop ? 0 : -1}
            onClick={() => {
              if (!disabled) onChange(opt.value);
            }}
            onKeyDown={(e) => {
              if (disabled || options.length === 0) return;
              let nextIndex = -1;
              if (e.key === "ArrowRight") {
                nextIndex = (index + 1) % options.length;
              } else if (e.key === "ArrowLeft") {
                nextIndex = (index - 1 + options.length) % options.length;
              } else if (e.key === "Home") {
                nextIndex = 0;
              } else if (e.key === "End") {
                nextIndex = options.length - 1;
              }
              if (nextIndex === -1) return;
              e.preventDefault();
              onChange(options[nextIndex].value);
              itemRefs.current[nextIndex]?.focus();
            }}
            className={cn(
              "inline-flex items-center justify-center gap-1.5 rounded-[6px] font-medium transition-all duration-150 cursor-pointer whitespace-nowrap min-w-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed",
              fullWidth && "flex-1",
              size === "sm"
                ? "h-[23px] px-2.5 text-[11.5px]"
                : "h-[26px] px-3 text-[12px]",
              active
                ? "surface-segmented-active text-foreground"
                : "text-muted-foreground enabled:hover:text-foreground",
            )}
          >
            {Icon && <Icon className={cn("shrink-0", size === "sm" ? "h-3 w-3" : "h-3.5 w-3.5")} />}
            <span className="truncate">{opt.label}</span>
            {opt.badge !== undefined && (
              <span
                className={cn(
                  "rounded-full px-1.5 py-0 font-mono text-[10px] tabular-nums",
                  active
                    ? "bg-muted text-foreground"
                    : "text-muted-foreground/80",
                )}
              >
                {opt.badge}
              </span>
            )}
          </button>
        );
      })}
    </div>
  );
}

/** macOS System Settings / OrbStack Inset Grouped section & row primitives. */
export function InsetGroup({
  title,
  action,
  description,
  className,
  children,
}: {
  title?: string;
  action?: React.ReactNode;
  description?: string;
  className?: string;
  children: React.ReactNode;
}) {
  return (
    <section className={cn("space-y-1.5", className)}>
      {(title || description || action) && (
        <div className="flex items-end justify-between gap-2 px-1">
          <div className="min-w-0">
            {title && (
              <h2 className="text-[11.5px] font-semibold tracking-[0.01em] text-muted-foreground">
                {title}
              </h2>
            )}
            {description && (
              <p className="mt-0.5 text-[11px] text-muted-foreground/80">{description}</p>
            )}
          </div>
          {action}
        </div>
      )}
      <div className="surface-card overflow-hidden rounded-[11px] divide-y divide-border">
        {children}
      </div>
    </section>
  );
}

export function InsetRow({
  title,
  description,
  badge,
  icon,
  children,
  className,
}: {
  title: string;
  description?: React.ReactNode;
  badge?: React.ReactNode;
  icon?: React.ReactNode;
  children?: React.ReactNode;
  className?: string;
}) {
  return (
    <div
      className={cn(
        "flex items-start sm:items-center justify-between gap-4 px-4 py-3.5",
        className,
      )}
    >
      <div className="flex items-start gap-2.5 min-w-0 flex-1">
        {icon && <div className="mt-0.5 shrink-0 text-muted-foreground">{icon}</div>}
        <div className="min-w-0">
          <div className="flex items-center gap-2 flex-wrap">
            <span className="text-[13px] font-medium text-foreground leading-snug">
              {title}
            </span>
            {badge}
          </div>
          {description && (
            <p className="mt-0.5 text-[11.5px] leading-relaxed text-muted-foreground">
              {description}
            </p>
          )}
        </div>
      </div>
      {children && <div className="shrink-0">{children}</div>}
    </div>
  );
}

export const Input = React.forwardRef<
  HTMLInputElement,
  React.InputHTMLAttributes<HTMLInputElement>
>(({ className, ...props }, ref) => (
  <input
    ref={ref}
    className={cn(
      "flex h-[30px] w-full rounded-[7px] border border-input bg-card px-2.5 py-1 text-[12.5px] text-foreground transition-colors placeholder:text-muted-foreground/60 shadow-[inset_0_1px_1.5px_rgba(0,0,0,0.03)] dark:shadow-[inset_0_1px_2px_rgba(0,0,0,0.22)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:border-foreground/30 disabled:cursor-not-allowed disabled:opacity-45",
      className,
    )}
    {...props}
  />
));
Input.displayName = "Input";

/** Custom-styled Select eliminating clunky native WKWebView dropdown arrows. */
export const Select = React.forwardRef<
  HTMLSelectElement,
  React.SelectHTMLAttributes<HTMLSelectElement>
>(({ className, children, ...props }, ref) => (
  <div className={cn("relative inline-flex h-[30px] w-full items-center text-[12.5px]", className)}>
    <select
      ref={ref}
      className="h-full w-full appearance-none rounded-[7px] border border-input bg-card pl-2.5 pr-7 text-[inherit] font-[inherit] text-foreground surface-control transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:border-foreground/30 disabled:cursor-not-allowed disabled:opacity-45 cursor-pointer"
      {...props}
    >
      {children}
    </select>
    <ChevronDown
      className={cn(
        "pointer-events-none absolute right-2 h-3.5 w-3.5 text-muted-foreground/80",
        props.disabled && "opacity-45",
      )}
    />
  </div>
));
Select.displayName = "Select";

export function Label({
  className,
  ...props
}: React.LabelHTMLAttributes<HTMLLabelElement>) {
  return (
    <label
      className={cn("block text-[11.5px] font-medium text-muted-foreground mb-1", className)}
      {...props}
    />
  );
}

/** Compact inline `?` tooltip rendered in a portal so drawers/cards never clip it. */
export function InfoTip({
  content,
  width = 232,
  ariaLabel,
  className,
}: {
  content: React.ReactNode;
  width?: number;
  ariaLabel?: string;
  className?: string;
}) {
  const btnRef = React.useRef<HTMLButtonElement>(null);
  const pinnedRef = React.useRef(false);
  const [pos, setPos] = React.useState<{ left: number; top: number; below: boolean } | null>(null);

  const updatePos = React.useCallback(() => {
    const el = btnRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const clampedWidth = Math.min(width, window.innerWidth - 24);
    const idealLeft = rect.left + rect.width / 2 - clampedWidth / 2;
    const left = Math.max(12, Math.min(window.innerWidth - clampedWidth - 12, idealLeft));
    const flipThreshold = width > 240 ? 185 : 110;
    const below = rect.top < flipThreshold;
    setPos({ left, top: below ? rect.bottom + 6 : rect.top - 6, below });
  }, [width]);

  const hide = React.useCallback(() => {
    pinnedRef.current = false;
    setPos(null);
  }, []);

  useTopOverlayEscape(pos !== null, hide);

  React.useEffect(() => {
    if (!pos) return;
    const onMove = () => updatePos();
    const onDocDown = (e: MouseEvent) => {
      if (btnRef.current && !btnRef.current.contains(e.target as Node)) {
        hide();
      }
    };
    window.addEventListener("scroll", onMove, true);
    window.addEventListener("resize", onMove);
    document.addEventListener("mousedown", onDocDown);
    return () => {
      window.removeEventListener("scroll", onMove, true);
      window.removeEventListener("resize", onMove);
      document.removeEventListener("mousedown", onDocDown);
    };
  }, [pos !== null, updatePos, hide]);

  return (
    <>
      <button
        ref={btnRef}
        type="button"
        data-infotip="true"
        onMouseEnter={updatePos}
        onMouseLeave={() => {
          if (!pinnedRef.current) setPos(null);
        }}
        onFocus={updatePos}
        onBlur={hide}
        onClick={(e) => {
          e.preventDefault();
          e.stopPropagation();
          if (pinnedRef.current) {
            hide();
          } else {
            pinnedRef.current = true;
            updatePos();
          }
        }}
        aria-label={ariaLabel ?? (typeof content === "string" ? content : getInfoAriaLabel())}
        className={cn(
          "inline-flex h-3.5 w-3.5 shrink-0 items-center justify-center rounded-full text-muted-foreground/65 transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:text-foreground cursor-help",
          className,
        )}
      >
        <HelpCircle className="h-[12px] w-[12px]" />
      </button>
      {pos &&
        typeof document !== "undefined" &&
        createPortal(
          <div
            role="tooltip"
            style={{
              left: pos.left,
              top: pos.top,
              width: Math.min(width, window.innerWidth - 24),
              transform: pos.below ? "none" : "translateY(-100%)",
            }}
            className="pointer-events-none fixed z-[100] rounded-[8px] bg-zinc-900 px-3 py-2 text-[11px] leading-relaxed text-zinc-50 shadow-lg ring-1 ring-white/10 dark:bg-[#27272f] dark:text-zinc-100 dark:ring-white/14"
          >
            {content}
          </div>,
          document.body,
        )}
    </>
  );
}

export function Card({
  className,
  ...props
}: React.HTMLAttributes<HTMLDivElement>) {
  return (
    <div
      className={cn("surface-card rounded-[11px] text-card-foreground", className)}
      {...props}
    />
  );
}

export function Switch({
  checked,
  onCheckedChange,
  disabled,
  className,
  id,
  title,
  "aria-label": ariaLabel,
  "aria-labelledby": ariaLabelledBy,
}: {
  checked: boolean;
  onCheckedChange: (v: boolean) => void;
  disabled?: boolean;
  className?: string;
  id?: string;
  title?: string;
  "aria-label"?: string;
  "aria-labelledby"?: string;
}) {
  return (
    <SwitchPrimitive.Root
      id={id}
      title={title}
      aria-label={ariaLabel}
      aria-labelledby={ariaLabelledBy}
      checked={checked}
      onCheckedChange={onCheckedChange}
      disabled={disabled}
      className={cn(
        "peer inline-flex h-[18px] w-[32px] shrink-0 cursor-pointer items-center rounded-full border border-transparent transition-colors duration-150 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-45",
        checked
          ? "bg-primary"
          : "bg-black/[0.14] dark:bg-white/[0.16]",
        className,
      )}
    >
      <SwitchPrimitive.Thumb
        className={cn(
          "pointer-events-none block h-[14px] w-[14px] rounded-full shadow-[0_1px_2px_rgba(0,0,0,0.28)] transition-transform duration-150",
          checked
            ? "translate-x-[15px] bg-primary-foreground"
            : "translate-x-[1px] bg-white dark:bg-zinc-200",
        )}
      />
    </SwitchPrimitive.Root>
  );
}

export function Drawer({
  open,
  onClose,
  title,
  subtitle,
  widthClass = "max-w-[600px]",
  bottomSlot,
  footer,
  children,
}: {
  open: boolean;
  onClose?: () => void;
  title: string;
  subtitle?: string;
  widthClass?: string;
  bottomSlot?: React.ReactNode;
  footer?: React.ReactNode;
  children: React.ReactNode;
}) {
  const contentRef = React.useRef<HTMLDivElement>(null);
  useTopOverlayEscape(open, onClose);
  useDialogFocusTrap(open, contentRef);

  return (
    <Dialog.Root open={open} modal={false}>
      <Dialog.Portal>
        <div
          aria-hidden="true"
          className="fixed inset-0 z-50 bg-black/32 animate-fade-in"
          onMouseDown={(e) => {
            if (e.target === e.currentTarget && onClose) onClose();
          }}
        />
        <Dialog.Content
          ref={contentRef}
          aria-modal="true"
          tabIndex={-1}
          onOpenAutoFocus={(e) => handleDialogOpenAutoFocus(e, contentRef.current)}
          onEscapeKeyDown={(e) => e.preventDefault()}
          onPointerDownOutside={(e) => e.preventDefault()}
          onFocusOutside={(e) => e.preventDefault()}
          onInteractOutside={(e) => e.preventDefault()}
          className={cn(
            "fixed inset-y-0 right-0 z-50 flex h-full w-full flex-col border-l border-border bg-card surface-overlay animate-drawer-in focus:outline-none",
            widthClass,
          )}
        >
          <div className="flex items-start justify-between gap-3 border-b border-border px-5 py-4">
            <div className="min-w-0 flex-1">
              <Dialog.Title className="text-[15px] font-semibold tracking-[-0.015em] truncate">
                {title}
              </Dialog.Title>
              {subtitle ? (
                <Dialog.Description className="mt-0.5 font-mono text-[11px] text-muted-foreground break-all">
                  {subtitle}
                </Dialog.Description>
              ) : (
                <Dialog.Description className="sr-only">{title}</Dialog.Description>
              )}
            </div>
            {onClose && (
              <Button
                variant="ghost"
                size="icon-sm"
                data-cancel-action="true"
                className="shrink-0"
                onClick={onClose}
                aria-label={getCloseAriaLabel()}
              >
                <X className="h-4 w-4" />
              </Button>
            )}
          </div>
          <div className="flex-1 overflow-y-auto px-5 py-4">{children}</div>
          {bottomSlot}
          {footer && (
            <div
              data-overlay-footer="true"
              className="flex flex-wrap items-center justify-between gap-2 border-t border-border bg-muted/60 px-5 py-3"
            >
              {footer}
            </div>
          )}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

export function Modal({
  open,
  onClose,
  title,
  subtitle,
  badge,
  widthClass = "max-w-3xl",
  footer,
  children,
}: {
  open: boolean;
  onClose?: () => void;
  title: string;
  subtitle?: string;
  badge?: React.ReactNode;
  widthClass?: string;
  footer?: React.ReactNode;
  children: React.ReactNode;
}) {
  const contentRef = React.useRef<HTMLDivElement>(null);
  useTopOverlayEscape(open, onClose);
  useDialogFocusTrap(open, contentRef);

  return (
    <Dialog.Root open={open} modal={false}>
      <Dialog.Portal>
        <div
          aria-hidden="true"
          className="fixed inset-0 z-50 bg-black/42 animate-fade-in"
          onMouseDown={(e) => {
            if (e.target === e.currentTarget && onClose) onClose();
          }}
        />
        <div className="pointer-events-none fixed inset-0 z-50 flex items-center justify-center p-4">
          <Dialog.Content
            ref={contentRef}
            aria-modal="true"
            tabIndex={-1}
            onOpenAutoFocus={(e) => handleDialogOpenAutoFocus(e, contentRef.current)}
            onEscapeKeyDown={(e) => e.preventDefault()}
            onPointerDownOutside={(e) => e.preventDefault()}
            onFocusOutside={(e) => e.preventDefault()}
            onInteractOutside={(e) => e.preventDefault()}
            className={cn(
              "pointer-events-auto relative flex max-h-[88vh] w-full flex-col overflow-hidden rounded-[13px] border border-border bg-card surface-overlay animate-modal-in focus:outline-none",
              widthClass,
            )}
          >
            <div className="flex items-start justify-between gap-3 border-b border-border px-5 py-4">
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2 flex-wrap">
                  <Dialog.Title className="text-[15px] font-semibold tracking-[-0.015em]">
                    {title}
                  </Dialog.Title>
                  {badge}
                </div>
                {subtitle ? (
                  <Dialog.Description className="mt-0.5 text-[12px] text-muted-foreground break-words">
                    {subtitle}
                  </Dialog.Description>
                ) : (
                  <Dialog.Description className="sr-only">{title}</Dialog.Description>
                )}
              </div>
              {onClose && (
                <Button
                  variant="ghost"
                  size="icon-sm"
                  data-cancel-action="true"
                  className="shrink-0"
                  onClick={onClose}
                  aria-label={getCloseAriaLabel()}
                >
                  <X className="h-4 w-4" />
                </Button>
              )}
            </div>
            <div className="flex-1 overflow-y-auto px-5 py-4">{children}</div>
            {footer && (
              <div
                data-overlay-footer="true"
                className="flex flex-wrap items-center justify-between gap-2 border-t border-border bg-muted/60 px-5 py-3"
              >
                {footer}
              </div>
            )}
          </Dialog.Content>
        </div>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
