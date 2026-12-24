<div align="center">

<img src="src-tauri/icons/128x128.png" width="76" height="76" alt="SSHift logo" />

# SSHift

**Cross-platform Git multi-account & SSH auto-routing desktop manager**  
Backed by native `~/.ssh/config` and `~/.gitconfig` — anti-mixup, zero private key exposure, and everything keeps working after you quit.

[![CI](https://github.com/SteveQuu/sshift/actions/workflows/ci.yml/badge.svg)](https://github.com/SteveQuu/sshift/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/SteveQuu/sshift?include_prereleases&label=release)](https://github.com/SteveQuu/sshift/releases)
[![Tauri](https://img.shields.io/badge/Tauri-2-24C8D8?logo=tauri&logoColor=white)](https://v2.tauri.app/)
[![Platform](https://img.shields.io/badge/platform-macOS%20%7C%20Windows-6366f1)](https://github.com/SteveQuu/sshift/releases)

[简体中文](README.md) · **English**

</div>

---

Juggling a work GitLab instance alongside personal and secondary GitHub accounts on one machine usually means hand-editing `~/.ssh/config` and Git `includeIf` rules — where one slip results in committing with the wrong email or hitting `Permission denied` with the wrong SSH key.

**SSHift** turns that setup into a clean, inspectable, reversible desktop workflow. It generates only standard Git and OpenSSH config snippets — no Git wrapper shims, no proxy daemon, and no platform login required.

## Design Principles

- **Native configs only**: Manages bounded sections inside `~/.ssh/config`, `~/.gitconfig`, and per-profile files under `~/.gitconfig.d/`, leaving hand-written config and non-Git hosts untouched. **Every rule keeps working even after quitting or uninstalling SSHift.**
- **Zero private key exposure**: Never reads, transmits, uploads, or backs up SSH private key contents — only file metadata, permission modes, and `.pub` public keys.
- **No sign-in or tokens**: Never asks for or stores GitHub / GitLab OAuth tokens or passwords.
- **Safe & reversible writes**: Checks disk file hashes before applying to prevent clobbering external edits, and snapshots plain-text configs automatically (retaining up to 50 backups). High-risk actions — deleting a profile, importing a rule pack, rotating keys, changing guard mode, and rolling back — require Diff confirmation.
- **Low memory footprint**: Closing the main window destroys the WebView by default, leaving a lightweight pure-Rust tray icon (~5–15 MB RAM). You can also switch to exiting immediately, or quit completely anytime via the tray menu or OS Quit shortcut (0 MB).

## Features

### Dashboard & Desktop Shortcuts
- Single-column overview with global status, counts for profiles / SSH keys / active rules / local repositories, and a collapsible attention list shown only when issues exist.
- Per-account SSH connectivity rows with one-click `.pub` copy, single-account connection checks, and jump links to referenced keys.
- Environment diagnostics showing Git version, OpenSSH version, `~/.ssh` directory permissions, and skipped non-Git host count (clickable to jump straight into **SSH Hosts**).
- Desktop keyboard shortcuts and Command Palette: **`⌘/Ctrl+K`** opens the global Command Palette (jump to pages, search profiles / SSH hosts / keys, copy public keys, or trigger actions), **`⌘/Ctrl+1–7`** switches main navigation pages, and **`⌘/Ctrl+R`** refreshes local state.

### Profiles & Master-Detail Workbench
- Supports **GitHub, GitLab, Gitee, Bitbucket**, and self-hosted Git servers, with enable/disable toggles and **Split (Workbench) / Cards / Table** views (defaulting to the Master-Detail Workbench on wide screens, with search & filters).
- **Master-Detail Profile Workbench**: Sticky profile rail on the left and a rich detail workspace on the right featuring a visual `Identity → Key → Host` chain and 4 focused tabs:
  - **Identity & Keys**: Git author name/email, routing strategy, SSH commit signing, and linked SSH key metadata;
  - **SSH Host Config**: All endpoint parameters paired with live `~/.ssh/config` (or `core.sshCommand`) snippet previews;
  - **Auto-Matching**: Unified view of local directory rules (with quick **Add Directory** & one-click removal) and remote URL rules;
  - **Diagnostics**: 2×2 checklist verifying private key permissions, `ssh-agent` cache status, local config sync & conflicts, and remote SSH key auth, with one-click **`-v Debug`**.
- Supports multiple SSH endpoints and aliases per profile, with a **Default for host** toggle marking which key handles raw connections to a domain when no alias is specified.
- Flexible repository matching scopes:
  - Local folder (applies to every repository inside a directory)
  - Repository owner / organization (recommended when sharing one host across multiple accounts; supports **Also match lowercase** and automatic SSH owner detection)
  - Single repository, all repositories on host, or SSH alias only
- Optional **automatic alias URL rewrite** (native Git `url.<alias>.insteadOf`), so secondary accounts can still use raw `git@github.com:...` URLs directly.
- Supports SSH alias routing or `core.sshCommand` key pinning, plus optional SSH commit signing.

### Live SSH Test Terminal
- Global Flex bottom-docked **Live SSH Test Terminal** (0px when closed, never overlaps page content) with collapse/expand height controls and output copying.
- Streams real-time results during batch **Test All** runs with a summary view and per-endpoint tabs, plus one-click **`-v Debug`** (`ssh -Tv`) to inspect the full handshake and offered keys.
- Compact **inline SSH Host terminal** built into the SSH Hosts drawer for `ssh -T` / `ssh -Tv` handshake debugging.

### Standalone SSH Hosts
- Dedicated **SSH Hosts** manager for VPS, Linux servers, and bastion hosts, directly accessible from the **primary sidebar navigation** (as well as the `⌘/Ctrl+K` Command Palette) — **strictly isolated to `~/.ssh/config`** without touching `~/.gitconfig` or Git routing rules.
- Full host CRUD, enable/disable toggles, purpose-isolated key binding, `ServerAliveInterval`, `ProxyJump` / `ProxyCommand`, and one-click adoption of unmanaged non-Git hosts outside the managed block.
- **1-click Terminal connect**, copy `ssh <alias>`, live handshake test, and a **system tray Quick-Connect submenu** to launch SSH sessions straight from the menu bar / tray.

### SSH Keys
- Scans `~/.ssh` and categorizes keys with **All / Git / SSH Host / Unassigned / Unsafe** purpose tabs, showing algorithm, key bits, SHA-256 fingerprint, permission status, and clickable references to linked profiles or SSH hosts, with default purpose isolation in Git vs. SSH Host key pickers.
- Generates **ED25519 / RSA / ECDSA** key pairs with collision-safe naming built from usage context, platform, and qualifier (auto-add to `ssh-agent` and macOS Keychain are off by default).
- **Import Existing Key**: Safely copies existing private keys (extensionless OpenSSH keys, `.pem`, `.key`) into `~/.ssh/` with `0600` permissions without modifying the source file, automatically carrying over sibling `.pub` files or deriving `.pub` losslessly.
- **Safe Key Rename**: Renames private and `.pub` key files together while automatically updating linked Git profile endpoints, SSH hosts, and signing paths (creating a config snapshot beforehand).
- **Live `.pub` Verification & Lossless Restoration**: Verifies `.pub` on disk before copying; if `.pub` was deleted while the private key remains intact, restores the exact `.pub` via native `ssh-keygen` without changing the key fingerprint.
- Open platform SSH key settings (including custom URLs), copy `ssh-copy-id` commands, fix unsafe permissions, rotate keys, and delete unreferenced keys safely to the OS trash.

### Routing Rules & Interactive Flow Map
- **List view**: Groups rules by local folder and remote URL with smooth pointer-based drag-and-drop reordering and up/down buttons (Git evaluates rules top-to-bottom; last match wins), plus custom rules and individual toggles.
- **Flow Map view**: Four-column SVG topology (`Match Rules → Profiles → SSH Entry → Key & Server`) that collapses auto-expanded variants per scope, highlights full directional chains on hover or click-pin, distinguishes overridden and conflicting edges, and links straight to profiles and keys.
- **Built-in Dual-GitHub Demo**: Switch to a read-only sample setup (auto-rewrite raw URL, default host, explicit alias, nested-folder override, and strict-mode block) without modifying any local config.
- **Live route simulator / tracer**: Accepts either a remote URL (auto-appending a trailing `/` when only the host and owner prefix are entered) or a local Git repository directory (automatically reading `remote.*.url` from `.git/config` read-only) to show the winning rule, overridden hits, effective SSH channel, and final private key.

### Repositories
- Scans multiple root directories and identifies each repo's effective identity source (auto rule, local `.git/config`, global config, or missing), remotes, resolved SSH key, and rule/key conflicts.
- **Switch Account** (single or batch): Rewrite the remote host alias, write a repo-local override, or add a folder rule.
- **Use Auto Rules**: Safely strips repo-local `user.name`, `user.email`, and `core.sshCommand` overrides from `.git/config` without touching code, commit history, or remote URLs.
- **Smart Clone**: Matches the right profile and alias from a pasted URL, streams clone progress, and verifies effective identity right after cloning.
- **Publish Local Project**: Four-step guided flow to publish an existing folder to an empty remote repo (`git init` → `remote add / set-url origin` → verify author email before committing → `git add` & `commit` → `git push -u`), with warnings for missing `.gitignore` alongside heavy folders, quick links to create an empty repo, live logs, and copyable command preview.
- Unified **Open ▾** menu to launch a repo in the file manager, terminal, VS Code, or IntelliJ IDEA.

### Config & Backups
- **Config Viewer (IDE split pane)**: Fixed sidebar grouping core files (`~/.ssh/config`, `~/.gitconfig`) and `~/.gitconfig.d/` profile snippets; line-numbered viewer highlighting managed vs. external sections, **All / Managed** toggle, copy action, and an auto-detected external editor menu.
- **Snapshots & Rollback**: Master-detail split view on wide screens displaying live rollback diffs (modal preview on narrow screens), forced Diff confirmation before restoring (creating a safety backup first), individual deletion, bulk cache cleanup, and direct snapshot folder access.
- **Pending Changes**: Unified and split diff preview for unstaged draft edits.

### Guard Modes, Migration & Preferences
- **Three protection modes**:
  - `Strict` (sets `useConfigOnly = true` and blocks commits when no rule matches)
  - `Default Fallback` (falls back to a chosen default profile when unmatched)
  - `Read-Only` (locks all config, key, and snapshot mutations)
- **Write strategy**: **Auto-Apply (Confirm High-Risk)** mode (routine saves snapshot and apply immediately; high-risk edits force Diff review) or **Full Draft** mode (stage edits and apply together).
- **JSON Rule Pack Import / Export**: Sanitized profile templates and routing rules (no private keys or local paths) supporting merge and replace workflows for new machines or teams.
- **Preferred Terminal Auto-Detection**: Auto-detects installed terminals across macOS, Windows, and Linux (e.g. Terminal, iTerm2, Ghostty, Warp, Kitty, Alacritty, WezTerm, Windows Terminal), switchable in **Settings** and the **SSH Hosts drawer**, and used consistently for SSH Host connect, tray quick-connect, Local Repos, and Smart Clone.
- **Appearance & Language**: Light, Dark, and System themes, plus English and Simplified Chinese UI.
- **Custom executable paths**: Optionally pin `git`, `ssh`, `ssh-keygen`, and `ssh-add` binary paths (useful when multiple OpenSSH binaries exist on Windows).
- **Signed in-app auto-updater**: Powered by `tauri-plugin-updater` and `tauri-plugin-process` under **Settings → Software Updates**. Checks GitHub Releases' `latest.json` quietly after launch by default (can be toggled off anytime) and verifies signatures before installing and relaunching.

## Download & Install

Grab the installer for your platform from GitHub [Releases](https://github.com/SteveQuu/sshift/releases):

| OS | Architecture | Package |
| --- | --- | --- |
| **macOS** | Apple Silicon (M1–M4) | `*_aarch64.dmg` |
| **Windows** | 64-bit (x64) | `*_x64-setup.exe` |

> Windows builds and unit tests are verified on GitHub Actions; interactive manual testing so far has focused on macOS. Bug reports from Windows users are very welcome.

### Requirements
- **Git**: `2.36+` recommended (required for native `hasconfig:remote.*.url:` remote URL rules; older versions still support folder-based `gitdir` routing).
- **OpenSSH**: System OpenSSH or Git's bundled `ssh` / `ssh-keygen`.
- **OS**: macOS 13.3+, or Windows 10 / 11 (with WebView2 Runtime).

### First-Launch Note (Unsigned Builds)
Release binaries are currently unsigned and unnotarized, so OS security warnings are expected on first launch:

- **macOS**: Drag `SSHift.app` into **Applications**. If macOS says the app is "damaged" or from an unidentified developer, clear the quarantine attribute once:
  ```zsh
  xattr -cr /Applications/SSHift.app
  ```
- **Windows**: If Microsoft Defender SmartScreen appears, choose **More info → Run anyway**.

## Quick Start

1. **Run initial discovery**: Launch SSHift to inspect your existing `~/.ssh/config` and `~/.gitconfig`. Nothing is written to disk until you confirm a Diff preview, and you can start in Read-Only mode anytime.
2. **Set up multiple accounts on one host (e.g. two GitHub accounts)**:
   - Open **SSH Keys**, generate separate keys for your personal (`alice`) and work (`acme-org`) accounts, and add each `.pub` key to the matching GitHub account.
   - **Primary (`alice`)**: Set host to `github.com`, enable **Default for host**, and add an Owner / Org scope for `alice`.
   - **Secondary (`acme-org`)**: Set host to `github.com`, leave **Default for host** off, add an SSH alias (e.g. `github-acme`), add an Owner / Org scope for `acme-org`, and enable **Auto-rewrite URLs to alias**.
3. **Verify your routing**: Open **Routing Rules → Flow Map** and paste a repository SSH URL or pick a local repo directory to confirm the winning profile, SSH channel, and key (or try the **Dual-GitHub Demo**).
4. **Clone or publish repos**:
   - Remote → Local: Click **Smart Clone** in the top bar or **Repositories** and paste the original URL.
   - Local → Remote: Click **Publish Local** in **Repositories**, pick a folder, choose your account, paste an empty repo's SSH URL, and push.

## How It Works

SSHift maintains marked managed blocks inside your native config files without altering content outside them:

```text
Remote URL / Local directory
  └──▶ Managed includeIf block in ~/.gitconfig (evaluated in order; last match wins)
         └──▶ ~/.gitconfig.d/<profile> (loads user.name, user.email, optional sshCommand)
                └──▶ Managed Host block in ~/.ssh/config (default host or alias → key + IdentitiesOnly yes)
```

Managed block markers:

```ini
# >>> SSHift managed start (do not edit manually) >>>
...
# <<< SSHift managed end <<<
```

## FAQ

<details>
<summary><strong>Do my rules keep working if I quit or uninstall SSHift?</strong></summary>

Yes. SSHift writes standard Git and OpenSSH configuration files and does not proxy Git commands at runtime. Quitting completely (0 MB RAM) or removing the app leaves all active routing rules intact.
</details>

<details>
<summary><strong>What does "Default for host" mean?</strong></summary>

When multiple profiles share the same domain (such as `github.com`), enabling **Default for host** selects the one account whose SSH key is used for raw connections to that domain without an SSH alias (only one profile per host can enable it). It has nothing to do with network proxies or VPNs.
</details>

<details>
<summary><strong>A repo is marked "Local .git/config". Does "Use Auto Rules" delete code?</strong></summary>

No. It means that repository defines `user.name` / `user.email` (or `core.sshCommand`) directly inside its own `.git/config`, which overrides global rules. Clicking **Use Auto Rules** only removes those local override entries and never touches source files, commit history, or remote URLs.
</details>

<details>
<summary><strong>Why doesn't "Also match lowercase" cover arbitrary mixed-case spellings?</strong></summary>

Hosts like GitHub treat usernames case-insensitively on the server, but Git's `hasconfig:remote.*.url:` matcher is strictly case-sensitive and `url.<alias>.insteadOf` only matches literal prefixes. To keep configs readable, **Also match lowercase** emits both your exact spelling and an all-lowercase variant (e.g. `MyOrg` and `myorg`).
</details>

<details>
<summary><strong>Does "Switch Account" redirect a repo to a repository under another username?</strong></summary>

No. **Switch Account** changes the identity and SSH key used to interact with the *same* remote repository (by rewriting the host alias, writing repo-local identity settings, or adding a folder rule); it keeps the `owner/repo.git` path unchanged. To point a local repo to a new repository under a different account, use **Repositories → Publish Local** and check **Replace existing origin**.
</details>

## Development & Building

### Prerequisites
- Node.js `22+`
- pnpm `12+`
- Rust `stable`
- macOS: Xcode Command Line Tools; Windows: MSVC Build Tools and WebView2

### Common Commands

```zsh
# Install frontend dependencies
pnpm install

# Launch Tauri desktop dev mode
pnpm tauri dev

# Type-check and build frontend
pnpm build

# Type-check only
pnpm typecheck

# Run frontend unit tests (Node built-in test runner, zero extra test deps)
pnpm test

# Run Rust tests
cargo test --manifest-path src-tauri/Cargo.toml

# Build installer for the current OS
pnpm tauri build
```

### Project Layout

```text
sshift/
├── scripts/
│   └── run-fe-tests.mjs        # Zero-dep frontend test runner (esbuild + node:test)
├── src/                        # React 19 + TypeScript + Tailwind CSS v4 + Zustand frontend
│   ├── components/             # Base UI primitives, app shell, CommandPalette, SshTestTerminal, DiffViewer & modals
│   ├── features/
│   │   ├── dashboard/          # Overview & SSH connectivity checks
│   │   ├── profiles/           # Account profiles, ProfileWorkbench, key prefill & editor drawer
│   │   ├── ssh-hosts/          # Standalone SSH Hosts drawer & inline handshake terminal
│   │   ├── keys/               # SSH key inventory (import, rename, .pub restore) & generator drawer
│   │   ├── rules/              # Routing rules list, interactive Flow Map & Dual-GitHub demo
│   │   ├── repos/              # Repo scanner, account switcher, Smart Clone & Publish Local
│   │   ├── config-diff/        # Config viewer & snapshot rollback center
│   │   ├── settings/           # Theme, language, preferred terminal, lifecycle, guard & rule packs
│   │   └── onboarding/         # Initial read-only discovery wizard
│   ├── lib/                    # Tauri IPC wrappers, i18n dictionary, utilities & unit tests (*.test.ts)
│   └── stores/                 # Zustand global state & unit tests
│       ├── appStore.ts         # Core config, keys, scan, and UI state
│       └── updaterStore.ts     # In-app update check and install state
├── src-tauri/                  # Tauri 2 + Rust backend
│   ├── src/core/               # Parsing, managed blocks, compilation, matching, diff & validation
│   ├── src/infra/              # Atomic writes, snapshots & permission fixer
│   │   └── cli_runner/         # Modular CLI helpers (keys / ssh_probe / terminals / tests)
│   ├── src/scanner/            # Repo scanning, rewrites, Smart Clone & publishing (scan / clone / publish / tests)
│   ├── src/commands/           # Domain-split Tauri IPC command handlers (config / keys / ssh / repos / snapshots / tests)
│   └── src/tray.rs             # System tray & window recreation
└── .github/workflows/          # CI checks (ci.yml) & multi-platform draft releases (release.yml)
```

### Releasing

1. Configure the updater signing secrets under **Settings → Secrets and variables → Actions**: `TAURI_SIGNING_PRIVATE_KEY` (required) and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` (optional, if the signing key is passphrase-protected).
2. Bump the version consistently in `package.json`, `src-tauri/tauri.conf.json`, and `src-tauri/Cargo.toml`.
3. Commit and push to `main`, then push the matching `v<version>` tag (or trigger **Actions → Release → Run workflow** manually):
   ```zsh
   git tag v0.1.2
   git push origin v0.1.2
   ```
4. Wait for CI to build the macOS (Apple Silicon) and Windows (x64) installers and upload the release assets (`.dmg`, `.app.tar.gz`, `-setup.exe`, and `latest.json` with embedded signatures) to the draft release.
5. Review the assets and click **Publish release** so `releases/latest/download/latest.json` serves updates to clients.

## License

No `LICENSE` file has been added to this repository yet. Add a license file (such as MIT) to the repository root when ready to define distribution terms.
