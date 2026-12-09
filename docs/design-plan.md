# SSHift（`sshift`）产品功能与技术设计方案

> **一句话定位**：基于原生 Git / OpenSSH 配置文件驱动的跨平台（macOS & Windows）极简桌面工具，让多 Git 账号、SSH 密钥与自动路由规则一目了然、安全可控。

## 1. 已确认的基础信息与关键决策

| 项目 | 设定 |
| :--- | :--- |
| **App 显示名称** | **SSHift** |
| **副标题** | Git 多账号与 SSH 自动路由管理工具 |
| **项目 / 仓库 / 包名** | `sshift` |
| **Bundle ID** | `com.sshift.desktop` |
| **技术栈** | Tauri 2 + Rust（后端） / React 19 + TypeScript + Vite + Tailwind CSS + shadcn/ui（前端） |
| **目标平台** | macOS（Apple Silicon + Intel，`.dmg`） / Windows（x64 / arm64，`.msi` / `.exe`） |
| **体积与性能目标** | 安装包约 **4–12 MB**；完全退出 **0 MB 内存**；关闭主窗口销毁 WebView，纯 Rust 托盘进程约 **5–15 MB** |
| **写入交互模式** | **折中方案**：日常保存即生效（自动备份 + 可选预览 Diff）；首次导入、删除账号、切换防串号模式、批量改仓**强制 Diff 预览确认**；设置页可切全草稿模式 |
| **关闭主窗口行为** | **默认最小化到托盘**（销毁 WebView，仅保留纯 Rust 轻量托盘），托盘菜单提供「完全退出（0 内存）」；设置页可改为关窗直接退出 |
| **界面语言** | 内置 **简体中文 / English 双语 i18n**（默认跟随系统语言） |

### 核心设计原则
1. **纯原生驱动（Zero Lock-in）**：所有规则落地为标准 `~/.ssh/config`、`~/.gitconfig` 与 `~/.gitconfig.d/*`。关闭或卸载后 Git / SSH 依然 100% 生效。
2. **无损托管（Non-destructive）**：通过主文件托管区块（`# >>> SSHift managed start` / `# <<< SSHift managed end`）写入，原样保留区块外的所有非 Git SSH 主机、`[filter "lfs"]`、代理配置与手工注释。
3. **私钥零暴露（Local & Private）**：Rust 后端绝不读取、不向前端返回、不备份明文私钥内容，无遥测联网。
4. **先看后写（Safe by Default）**：原子写入（临时文件 -> 权限校验 -> `rename`）+ 外部变更 hash 检测 + 自动历史快照回滚。

## 2. 通用化标准范式与首次安装引导

不硬编码特定本机配置，而是把「独立密钥 + `IdentitiesOnly yes` + Host 直连/别名 + `~/.gitconfig.d/` 身份子文件 + `includeIf` 自动路由 + 可选 `useConfigOnly`」抽象为通用标准范式。

首次启动执行**只读探测**（用户确认前不修改任何文件），按 4 类初始环境分流：
- **A. 全新空白环境**：3 步向导新建第 1 个账号档案 + 生成 `ed25519` 密钥 + 复制公钥。
- **B. 传统单账号**（仅有全局 `[user]`）：可选「平滑迁移为默认账号档案」或「暂保留为全局兜底」。
- **C. 存量复杂配置**（手工多账号 / 其他路径 `includeIf` / 混杂云主机 SSH）：
  - **非 Git SSH 主机**（如 `root@`、跳板机、云主机）：默认跳过，原样保留在托管区块外。
  - **已有 Git SSH / `includeIf`**：支持逐条勾选「导入并托管」或「保持外部手工」（未托管条目仍参与冲突检测与命中诊断）。
- **D. 已有 SSHift 托管区块 / 重装**：直接加载托管区块进入主界面。

**3 档渐进式防串号模式**：
- `严格防串号`：移除全局 `name/email`，开启 `useConfigOnly = true`，未命中规则禁止提交。
- `默认账号兜底`：保留一个默认全局身份给未命中规则的仓库，命中规则自动覆盖（适合新手过渡）。
- `只读观察模式`：仅扫描展示状态，不改写任何配置文件。

## 3. 「一个 SSH 对应多个仓库」4 层解耦模型

- **`SshKey`（独立实体，不读私钥内容）** `1 : N` → **`SshEndpoint`**（支持多平台/多账号复用同一把密钥、引用反查、防误删保护、一键密钥轮换）
- **`Profile`（Git 身份 `name/email`）** `1 : N` → **`SshEndpoint`**（1 个身份可挂 1 到多个服务器端点，默认表单只显 1 个，按需「+ 添加端点」）
- **`Profile` / `SshEndpoint`** `1 : N` → **`MatchScope`**（匹配粒度：`整站所有仓库` / `多个 Owner/Group 命名空间` / `单仓白名单` / `仅按别名匹配` / `父目录或单仓 gitdir/i:`，支持 `ssh://`、`git@:`、`https://` 与大小写兼容变体）
- **`MatchScope`** `1 : N` → **`GitIncludeRule`** → 自动覆盖任意数量 **`ScannedRepo`**（含多 remote：`origin` / `upstream` / `mirror` 各自 SSH 路由与冲突高亮）

## 4. 视觉风格与六大核心页面

- **风格**：参考 OrbStack / Linear / Raycast 极简现代风格；浅色 / 暗黑 / 跟随系统；macOS 透明沉浸标题栏与侧边栏毛玻璃，Windows 11 Mica 降级纯色；等宽字体展示 Host / 端口 / URL / 路径 / 指纹 / Diff；账号自定义徽章色。
- **布局**：固定左侧栏（~200px）+ 极简顶栏（44px，含 `Cmd/Ctrl + K` 与草稿胶囊按钮）+ 主内容区 + 右侧滑出抽屉（Drawer）。
- **页面**：
  1. **总览（Dashboard）**：Git 版本检测（校验 ≥ 2.36）、OpenSSH 状态、3 档防串号开关、指标卡、一键全量测活、智能 Clone 与命中测试入口。
  2. **账号档案（Profiles）**：卡片/表格切换、多端点与匹配范围编辑抽屉、路由策略（SSH 别名 / `core.sshCommand`）、Host 冲突检测（含未托管 Host）、双向反查命中仓库。
  3. **SSH 密钥（Keys）**：扫描 `~/.ssh/`、`ed25519` 生成、一键复制 `.pub` 与平台快捷链接、权限检测与修复（macOS `chmod 600` / Windows `icacls`）、引用反查、防误删、一键密钥轮换。
  4. **路由规则（Rules）**：`gitdir/i:` 与 `hasconfig:remote.*.url:` 可视化分组、拖拽排序、实时命中模拟器（含 `ssh -G` 与覆盖冲突提示）。
  5. **本地仓库（Repos）**：并发扫描、按账号/密钥/目录/异常筛选、多 remote 展开、真实生效身份（`git config --show-origin`）、一键切换账号 / 清除局部覆盖 / 合并父目录规则、智能 Clone 助手。
  6. **配置与备份（Config & Diff）**：Unified/Split Diff 预览、托管区与手工区高亮查看、历史快照时间线（不含私钥）与一键回滚。
  7. **设置（Settings）**：外观、中英双语、关窗托盘/退出策略、折中/草稿写入模式、Git/OpenSSH 可执行路径、JSON 规则包导入导出（不含私钥）。

## 5. 分阶段迭代计划

- **Phase 1 — MVP 闭环**
  - Tauri 2 + React 19 + TypeScript + Tailwind CSS + shadcn/ui + 中英双语 i18n 骨架与 release 体积瘦身配置（`opt-level = "s"`, `lto = true`, `strip = true`, `panic = "abort"`, `codegen-units = 1`）
  - 纯 Rust 轻量托盘（关窗销毁 WebView，支持重新唤起与完全退出）
  - 首次启动 4 场景通用只读探测与导入向导（自动跳过非 Git 主机，支持逐条勾选）
  - 4 层模型 MVP（独立密钥复用 + 账号档案多端点 CRUD + 整站/多组织/别名/目录匹配范围）
  - 托管区块无损解析/生成 + 外部变更 hash 校验 + Unified Diff 预览（折中写入模式）+ 原子写入 + 快照回滚
  - SSH 密钥列表、生成 `ed25519`、复制公钥、跨平台权限修复（`chmod` / `icacls`）、引用保护
  - `ssh -T` 连通性测试 + 3 档防串号模式
- **Phase 2 — 强控制与诊断**
  - 本地仓库并发扫描（真实 `git config --show-origin` + `ssh -G` + 多 remote 冲突检测）
  - 批量/单仓切换账号、清除局部覆盖、合并父目录规则
  - 路由规则拖拽排序 + URL/路径实时命中模拟器
  - 智能 Clone 助手
- **Phase 3 — 极致体验与双端发布**
  - 全局命令面板（`Cmd/Ctrl + K`）、JSON 规则包导入导出（不含私钥）
  - Windows 深度适配验证（`icacls`、OpenSSH 路径、`CREATE_NO_WINDOW`）
  - GitHub Actions 双端自动构建发布（`.dmg` / `.msi` / `.exe`）
  - 可选增强：SSH Commit 签名（`gpg.format = ssh`）、定制 App 图标与动效
