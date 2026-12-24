<div align="center">

<img src="src-tauri/icons/128x128.png" width="76" height="76" alt="SSHift logo" />

# SSHift

**跨平台 Git 多账号与 SSH 自动路由桌面管理工具**  
基于原生 `~/.ssh/config` 与 `~/.gitconfig`，防串号、私钥零暴露、退出后配置依然独立生效。

[![CI](https://github.com/SteveQuu/sshift/actions/workflows/ci.yml/badge.svg)](https://github.com/SteveQuu/sshift/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/SteveQuu/sshift?include_prereleases&label=release)](https://github.com/SteveQuu/sshift/releases)
[![Tauri](https://img.shields.io/badge/Tauri-2-24C8D8?logo=tauri&logoColor=white)](https://v2.tauri.app/)
[![Platform](https://img.shields.io/badge/platform-macOS%20%7C%20Windows-6366f1)](https://github.com/SteveQuu/sshift/releases)

**简体中文** · [English](README.en.md)

</div>

---

同一台电脑上同时维护公司 GitLab、个人 GitHub 主号和副号时，经常需要手改 `~/.ssh/config` 与 `includeIf`，一不小心就会用错邮箱提交或因为走错 SSH 私钥导致 `Permission denied`。

**SSHift** 把这些配置整理成可视化、可验证、可回滚的桌面工作流：它只生成标准的 Git 与 OpenSSH 配置片段，不接管你的 Git 命令，也不要求你登录任何代码托管平台账号。

## 设计原则

- **纯原生配置**：仅读写 `~/.ssh/config`、`~/.gitconfig` 的托管区块及 `~/.gitconfig.d/*` 账号片段，保留你原有手写配置与非 Git 主机；**退出甚至卸载 SSHift 后，所有规则继续正常生效**。
- **私钥零暴露**：绝不读取、传输、上传或备份 SSH 私钥文件内容，仅检查文件存在性、权限元信息与 `.pub` 公钥。
- **免登录、无 Token**：不申请也不保存 GitHub / GitLab OAuth 授权或密码。
- **安全可回滚**：写入前先做磁盘哈希校验防止覆盖外部修改，并自动备份纯文本配置快照（最多保留 50 条）；删除账号、导入规则包、轮换密钥、切换防串号模式与回滚强制弹出 Diff 预览。
- **轻量常驻**：关闭主窗口默认销毁 WebView，仅保留纯 Rust 轻量托盘（约 5–15 MB 内存）；也可切换为直接退出，或随时通过托盘菜单 / 系统退出彻底释放（0 MB）。

## 核心功能

### 总览与桌面快捷键
- 集中展示全局状态、账号档案 / SSH 密钥 / 生效规则 / 本地仓库数量以及异常提醒折叠列表。
- 单行列出各账号 SSH 连通性，支持一键复制公钥、单账号测试与快捷跳转到关联密钥。
- 自动探测本机 Git 版本、OpenSSH 版本、`~/.ssh` 目录权限及跳过托管的非 Git 主机数量（可一键直达 **SSH 主机** 抽屉）。
- 内置桌面快捷键与命令面板：**`⌘/Ctrl+K`** 唤起全局命令面板（快速跳转页面、搜索账号 / SSH 主机 / 密钥、复制公钥或触发操作），**`⌘/Ctrl+1–7`** 快速切换主导航页，**`⌘/Ctrl+R`** 刷新本机配置。

### 账号档案与工作台视图
- 支持 **GitHub、GitLab、Gitee、Bitbucket** 与自建 Git 服务，提供 **工作台（Master-Detail 分栏）/ 卡片 / 表格** 三种视图切换（宽屏默认工作台视图，条目较多时自动展开搜索与筛选）。
- **账号档案工作台**：左侧固定账号导航栏，右侧集中展示 `Identity → Key → Host` 可视化链路与 4 个详情标签页：
  - **账号与密钥**：Git 提交署名、邮箱、路由策略、SSH 提交签名与关联密钥详情；
  - **SSH Host 配置**：展示全部端点参数与精确同步的 `~/.ssh/config`（或 `core.sshCommand`）配置预览；
  - **自动匹配规则**：集中展示本地目录（含快捷「添加本地目录」与一键移除）及远程仓库 URL 匹配规则；
  - **连接诊断**：2×2 排查清单，逐项核验私钥权限、`ssh-agent` 加载状态、本地配置同步与冲突、远程公钥认证结果，并支持一键 `-v 详细诊断`。
- 每个账号可配置多个 SSH 端点与多个别名，并清晰标注是否设为 **「该站默认」**（未指定别名、直接连原域名时默认使用的账号私钥）。
- 灵活的自动匹配方式：
  - 按本地文件夹（目录内所有仓库自动命中）
  - 按仓库归属（平台用户名 / 组织名，多账号共用同平台推荐；支持「同时匹配全小写」与一键自动检测公钥对应的平台用户名）
  - 按单个指定仓库 / 整站匹配 / 仅 SSH 别名
- 支持开启 **「自动重写原链接到别名」**（生成原生 Git `url.<alias>.insteadOf`），副号也可直接粘贴 `git@github.com:...` 原链接推拉。
- 支持选择 SSH 别名路由或 `core.sshCommand` 路由策略，以及可选的 SSH Commit 签名配置。

### 实时连接测试终端
- 全局底部 Flex 停靠式 **实时连接测试终端**（关闭时 0px，绝不遮挡页面内容），支持折叠、高度展开与复制输出。
- 批量「测试全部」流式实时回显各端点耗时与认证用户，支持汇总视图与单端点标签页切换，失败条目可直接点击 **`-v 诊断`** 运行 `ssh -Tv` 排查握手与私钥匹配过程。
- SSH 主机抽屉内置紧凑型内联测试终端，支持 `ssh -T` / `ssh -Tv` 实时握手验证与日志复制。

### 独立 SSH 主机管理
- 面向 VPS、Linux 服务器与跳板机的独立 **SSH 主机** 管理，直接常驻 **左侧主导航栏**（并同步支持 `⌘/Ctrl+K` 命令面板打开），**严格隔离于 `~/.ssh/config` 托管区块**，绝不污染 Git 配置与路由规则。
- 支持托管主机增删改查、启停开关、密钥用途隔离绑定、心跳保活（`ServerAliveInterval`）、`ProxyJump` / `ProxyCommand` 以及一键迁入 `~/.ssh/config` 块外已有服务器。
- 支持 **一键拉起终端直连**、复制 `ssh <alias>` 命令、实时测试连通性，以及 **系统托盘「SSH 主机快捷连接」子菜单** 直接打开终端连接。

### SSH 密钥管理
- 自动扫描 `~/.ssh` 现有密钥，按 **全部 / Git / SSH 主机 / 未分类 / 权限异常** 用途标签分类展示算法、位数、SHA-256 指纹、权限状态与引用位置（支持跳转到关联 Git 账号或 SSH 主机），默认按用途隔离候选密钥（避免把 Git 私钥误绑到 VPS，或反之）。
- 可视化生成 **ED25519 / RSA / ECDSA** 密钥对：按用途场景、平台与区分标识自动拼接防重名文件名；自动加入 `ssh-agent` 与 macOS 钥匙串默认关闭，按需开启。
- **导入已有密钥**：支持从本机任意目录安全导入已有私钥（无后缀 OpenSSH 私钥 / `.pem` / `.key`），原文件只读不改动，自动复制到 `~/.ssh/`、修复 `0600` 权限并同步带入或无损生成 `.pub` 公钥。
- **安全重命名密钥**：同步重命名私钥与 `.pub` 文件，自动更新已关联的 Git 账号端点、SSH 主机与签名路径并提前创建配置快照。
- **实时 `.pub` 校验与无损公钥恢复**：复制公钥前实时校验磁盘文件，若 `.pub` 缺失而私钥完好，可一键通过原生 `ssh-keygen` 无损导出同名 `.pub`（指纹不变，无需重新上传）。
- 支持快捷打开平台添加公钥页面（支持自定义地址）、复制 `ssh-copy-id` 命令、一键修复异常权限、轮换密钥以及受引用保护的安全移入废纸篓。

### 路由规则与交互式链路图
- **列表视图**：按「本地文件夹」与「远程仓库地址」分组展示全部规则，支持实时跟手拖拽与上下按钮调整优先级（Git 规则按先后顺序加载，后者覆盖前者），支持新增自定义规则与单条启停。
- **链路图视图**：四列 SVG 交互拓扑图（`匹配入口 → 账号档案 → SSH 入口 → 私钥与服务器`），自动折叠同作用域展开的多条规则，悬停预览 / 点击锁定双向高亮，冲突边与被覆盖边用不同样式区分，悬停节点可直接跳转对应账号或密钥。
- **内置双 GitHub 示例**：无需改动本机配置，一键切换到虚拟双号案例（原链接自动改写、该站默认、手动别名、嵌套目录覆盖、陌生仓库严格拦截），直观理解多账号分流逻辑。
- **实时命中模拟 / 追踪**：支持输入远程 URL（仅填到账号/组织前缀时自动补 `/` 试跑）或本机 Git 仓库目录（自动只读提取 `.git/config` 里的 `remote.*.url` 联合判定），显示实际胜出规则、SSH 通道与最终私钥。

### 本地仓库
- 支持配置多个扫描根目录，批量识别每个仓库实际生效的提交身份来源（自动规则 / 局部 `.git/config` / 全局配置 / 未命中）、多远程地址、实际 SSH 密钥与规则冲突。
- **一键切换账号**（批量或单个）：可选改写远程地址别名、写入项目本地 `.git/config` 或补充目录匹配规则。
- **恢复自动匹配**：安全移除项目 `.git/config` 内手动写死的 `user.name`、`user.email` 及 `core.sshCommand`（不影响代码、提交历史与远程仓库地址）。
- **智能 Clone**：粘贴原始仓库地址自动匹配账号与别名，实时显示克隆进度并在完成后自动核验命中身份。
- **推送本地项目**：四步引导将已有本地目录一键推到远程空仓库（`git init` → `remote add / set-url origin` → 提交前校验实际邮箱防串号 → `git add` & `commit` → `git push -u`），内置缺失 `.gitignore` 且含大目录提醒、快捷跳转平台建仓、实时日志及命令预览复制。
- 提供统一 **打开 ▾** 菜单，快速用文件管理器、终端、VS Code 或 IntelliJ IDEA 打开项目。

### 配置与备份
- **配置文件（IDE 分栏只读查看）**：固定侧栏区分核心配置（`~/.ssh/config`、`~/.gitconfig`）与 `~/.gitconfig.d/` 账号片段；代码区提供逐行行号、托管区高亮、「全部 / 仅托管区」筛选、复制以及自动探测本机已安装编辑器外部打开。
- **历史快照与回滚**：宽屏 Master-Detail 分栏实时对比当前文件与历史快照 Diff，支持强制 Diff 确认回滚（回滚前先自动备份当前配置）、单条删除、批量清理缓存（保留最近 5 条或全部清空）及打开快照目录。
- **待应用变更**：支持统一视图 / 左右分栏两种模式预览未落盘草稿。

### 防串号保护、迁移与外观
- **三种防串号模式**：
  - `严格模式`（写入 `useConfigOnly = true`，未命中规则时禁止自动署名提交）
  - `默认兜底模式`（未命中规则时回退到指定的默认账号）
  - `只读观察模式`（锁定所有配置、密钥与快照写入操作）
- **写入策略**：支持「即时写入（高危确认）」（日常保存即自动备份写入，高风险操作强制 Diff）与「全草稿模式」（暂存全部改动后统一预览应用）。
- **JSON 规则包导入 / 导出**：仅包含脱敏后的账号模板与路由规则（绝不含私钥与本机路径），支持合并或替换模式，适合换机或团队分发。
- **默认终端自动检测与切换**：自动探测 macOS / Windows / Linux 本机已安装终端（如 Terminal、iTerm2、Ghostty、Warp、Kitty、Alacritty、WezTerm、Windows Terminal 等），可在 **设置** 与 **SSH 主机抽屉** 中随时切换，统一应用于 SSH 主机直连、托盘快捷连接、本地仓库与智能 Clone。
- **外观与语言**：支持浅色 / 暗黑 / 跟随系统主题，以及简体中文 / English 双语切换。
- **自定义工具路径**：可在设置中显式指定 `git`、`ssh`、`ssh-keygen` 与 `ssh-add` 可执行文件路径。
- **签名应用内自动更新**：基于 `tauri-plugin-updater` 与 `tauri-plugin-process`，可在 **设置 → 软件更新** 中检查、下载并重启安装带签名校验的更新。应用默认在启动后静默请求 GitHub Releases 的 `latest.json` 检查新版本，可随时在设置中关闭。

## 下载与安装

前往 GitHub [Releases](https://github.com/SteveQuu/sshift/releases) 页面下载对应安装包：

| 系统 | 架构 | 安装包 |
| --- | --- | --- |
| **macOS** | Apple Silicon（M1–M4） | `*_aarch64.dmg` |
| **Windows** | 64-bit（x64） | `*_x64-setup.exe` |

> Windows 版本已通过 GitHub Actions 编译与单元测试；目前主要在 macOS 上完成了实机回归测试，欢迎在 Windows 上使用并反馈问题。

### 环境要求
- **Git**：推荐 `2.36` 及以上（原生支持 `hasconfig:remote.*.url:` 按远程地址自动匹配；更低版本仍可使用按本地目录匹配）。
- **OpenSSH**：系统自带或 Git 附带的 `ssh` / `ssh-keygen`。
- **操作系统**：macOS 13.3+，或 Windows 10 / 11（需 WebView2 运行时）。

### 首次打开提示（未签名构建）
当前 Release 构建暂未配置商业代码签名证书，首次启动时系统可能会弹出安全拦截：

- **macOS**：将 `SSHift.app` 拖入「应用程序」后，如提示“已损坏，无法打开”或“无法验证开发者”，在终端执行一次：
  ```zsh
  xattr -cr /Applications/SSHift.app
  ```
- **Windows**：如弹出 Microsoft Defender SmartScreen 提示，点击 **更多信息 → 仍要运行**。

## 快速上手

1. **首次导入**：打开 SSHift 后根据导入向导探测本机现有 `~/.ssh/config` 与 `~/.gitconfig`；在确认 Diff 预览前不会修改任何磁盘文件，也可先以「只读观察模式」进入。
2. **添加多个同平台账号（以双 GitHub 为例）**：
   - 在 **SSH 密钥** 页分别为个人号（如 `alice`）和工作号（如 `acme-org`）生成密钥对，并将 `.pub` 公钥上传到对应 GitHub 账号。
   - **主号（`alice`）**：服务器填 `github.com`，开启 **「该站默认」**，自动匹配范围选「按仓库归属：`alice`」。
   - **副号（`acme-org`）**：服务器填 `github.com`，关闭「该站默认」，添加一个 SSH 别名（如 `github-acme`），自动匹配范围选「按仓库归属：`acme-org`」并勾选 **「自动重写原链接到别名」**。
3. **验证路由**：打开 **路由规则 → 链路图**，输入仓库 SSH 地址或选择本地项目目录，确认命中账号、改写通道和最终私钥无误（也可以先点 **「双 GitHub 示例」** 体验）。
4. **日常克隆 / 推送已有项目**：
   - 拉取远程仓库：在顶栏或 **本地仓库** 页点击 **「智能 Clone」**，直接粘贴原始地址即可。
   - 推送已有本地目录：在 **本地仓库** 页点击 **「推送本地项目」**，按步骤选目录、选账号、粘空仓库 SSH 地址即可一键提交并推送。

## 工作原理

SSHift 仅在配置文件中维护带起止标记的托管区块，区块外内容原样保留：

```text
仓库地址 / 本地目录
  └──▶ ~/.gitconfig 中的 includeIf 托管区块（按顺序匹配，后者覆盖前者）
         └──▶ ~/.gitconfig.d/<profile>（加载 user.name / user.email / 可选 sshCommand）
                └──▶ ~/.ssh/config 托管区块（通过「该站默认」或别名映射到对应私钥 + IdentitiesOnly yes）
```

托管区块边界示例：

```ini
# >>> SSHift managed start (do not edit manually) >>>
...
# <<< SSHift managed end <<<
```

## 常见问题

<details>
<summary><strong>退出或卸载 SSHift 后，配置还会生效吗？</strong></summary>

会。SSHift 生成的是 Git 与 OpenSSH 原生读取的标准配置文件，运行时不劫持 Git 流量；即使完全退出（0 MB 内存）或卸载应用，原有自动切换规则依然生效。
</details>

<details>
<summary><strong>什么是「该站默认」？</strong></summary>

当你在同一服务器（例如 `github.com`）有多个账号时，直接连接原始域名且未使用 SSH 别名时默认拿哪把私钥，由开启「该站默认」的那 1 个账号决定（同一域名/IP 只能开启一个）。它与网络代理/VPN 无关。
</details>

<details>
<summary><strong>本地仓库显示「局部 .git/config」，点「恢复自动匹配」会删代码吗？</strong></summary>

不会。它表示该项目自己的 `.git/config` 里手动写死了 `user.name` / `user.email`（或 `core.sshCommand`），优先级高于全局自动规则。点击「恢复自动匹配」只会移除这几项本地覆写，交回 SSHift 规则统一管理，不会影响代码、提交历史或远程仓库地址。
</details>

<details>
<summary><strong>为什么按仓库归属的「同时匹配全小写」不能匹配任意大小写混写？</strong></summary>

GitHub 等平台服务端本身不区分用户名大小写，但 Git 本地的 `hasconfig:remote.*.url:` 条件匹配严格区分大小写，且 `url.<alias>.insteadOf` 不支持通配符。为保持配置文件清晰可读，勾选「同时匹配全小写」后会同时生成你填写的原写法与全小写两种规则（例如 `MyOrg` 与 `myorg`）。
</details>

<details>
<summary><strong>「切换账号」会把本地仓库推到另一个账号名下的同名库吗？</strong></summary>

不会。「切换账号」只切换访问和提交时使用的身份与私钥（改写主机别名、写入项目本地身份或添加目录规则），不会修改 URL 中的 `owner/repo.git` 路径；如需将整个仓库换绑到另一个账号下的新仓库，请使用 **本地仓库 → 推送本地项目** 并勾选替换已有 `origin`。
</details>

## 本地开发与构建

### 前置依赖
- Node.js `22+`
- pnpm `12+`
- Rust `stable` 工具链
- macOS：Xcode Command Line Tools；Windows：MSVC Build Tools 与 WebView2

### 常用命令

```zsh
# 安装前端依赖
pnpm install

# 启动 Tauri 桌面开发模式
pnpm tauri dev

# 前端类型检查与生产构建
pnpm build

# 仅前端类型检查
pnpm typecheck

# 运行前端单元测试（基于 Node 内置测试运行器，零额外测试依赖）
pnpm test

# 运行 Rust 单元测试与集成测试
cargo test --manifest-path src-tauri/Cargo.toml

# 打包当前平台桌面安装包
pnpm tauri build
```

### 目录结构

```text
sshift/
├── scripts/
│   └── run-fe-tests.mjs        # 零依赖前端单元测试运行器（esbuild + node:test）
├── src/                        # React 19 + TypeScript + Tailwind CSS v4 + Zustand 前端
│   ├── components/             # 通用基础组件、应用壳层、CommandPalette 命令面板、SshTestTerminal、DiffViewer 与弹窗
│   ├── features/
│   │   ├── dashboard/          # 总览页
│   │   ├── profiles/           # 账号档案页、ProfileWorkbench 工作台视图、预填推导与编辑抽屉
│   │   ├── ssh-hosts/          # 独立 SSH 主机抽屉管理与内联连接测试
│   │   ├── keys/               # SSH 密钥管理页（导入、重命名、无损恢复 .pub）与生成抽屉
│   │   ├── rules/              # 路由规则列表、交互式链路图与双 GitHub 示例
│   │   ├── repos/              # 本地仓库扫描、账号切换、智能 Clone、推送本地项目
│   │   ├── config-diff/        # 配置文件查看器与历史快照回滚
│   │   ├── settings/           # 外观、语言、默认终端、关闭策略、防串号与规则包导入导出
│   │   └── onboarding/         # 首次只读探测与导入向导
│   ├── lib/                    # Tauri IPC 封装、双语词典、工具函数及单元测试（*.test.ts）
│   └── stores/                 # Zustand 全局状态及单元测试
│       ├── appStore.ts         # 配置、密钥、扫描与界面主状态
│       └── updaterStore.ts     # 应用内更新检查与安装状态
├── src-tauri/                  # Tauri 2 + Rust 后端
│   ├── src/core/               # 配置解析、托管区块、规则编译、路由匹配、Diff 与校验
│   ├── src/infra/              # 原子落盘、快照管理、权限修复
│   │   └── cli_runner/         # 按职责拆分的外部 CLI 执行（keys / ssh_probe / terminals / tests）
│   ├── src/scanner/            # 本地仓库扫描、改写、智能 Clone 与推送（scan / clone / publish / tests）
│   ├── src/commands/           # 按领域拆分的 Tauri IPC 命令（config / keys / ssh / repos / snapshots / tests）
│   └── src/tray.rs             # 系统托盘与窗口重建
└── .github/workflows/          # CI 校验（ci.yml）与多平台草稿发版（release.yml）
```

### 发版流程

1. 提前在仓库 **Settings → Secrets and variables → Actions** 中配置更新签名密钥：`TAURI_SIGNING_PRIVATE_KEY`（必填）与 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`（可选，私钥设密时填写）。
2. 同步更新三处版本号：`package.json`、`src-tauri/tauri.conf.json`、`src-tauri/Cargo.toml`。
3. 提交并推送到 `main`，然后推送对应 `v<版本号>` 标签（或在 GitHub `Actions → Release` 手动点击 **Run workflow**）：
   ```zsh
   git tag v0.1.2
   git push origin v0.1.2
   ```
4. 等待 CI 构建 macOS（Apple Silicon）与 Windows（x64）安装包，并上传精简更新产物（`.dmg`、`.app.tar.gz`、`-setup.exe` 与含内嵌签名的 `latest.json`）至 Draft Release。
5. 核对产物无误后务必点击 **Publish release** 正式发布，确保 `releases/latest/download/latest.json` 可正常向客户端提供更新。

## 许可证

当前仓库暂未添加独立 `LICENSE` 文件。如需明确开源授权条款，请在仓库根目录补充相应许可证（例如 MIT）。
