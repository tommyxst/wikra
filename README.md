<div align="center">

# Wikra

**面向个人的 Windows 本地优先 LLM Wiki 知识工作台，100% 兼容 Obsidian**

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D4?style=flat-square)](https://github.com/tommyxst/wikra)
[![Tauri](https://img.shields.io/badge/Tauri-2.12-24C8D8?style=flat-square)](src-tauri/Cargo.toml)
[![Rust](https://img.shields.io/badge/Rust-1.92%2B-DEA584?style=flat-square)](src-tauri/Cargo.toml)
[![Vue](https://img.shields.io/badge/Vue-3.5%20%C2%B7%20TypeScript-42B883?style=flat-square)](package.json)
[![SQLite](https://img.shields.io/badge/Index-SQLite%20FTS5-0F80CC?style=flat-square)](src-tauri/Cargo.toml)
[![MCP](https://img.shields.io/badge/MCP-stdio%20Read--Only-6E56CF?style=flat-square)](src-tauri/src/mcp.rs)
[![License: MIT](https://img.shields.io/badge/License-MIT-2EA043?style=flat-square)](LICENSE)

[核心闭环](#核心闭环与工程底线) · [功能一览](#核心功能) · [目录约定](#知识库目录约定) · [只读 MCP](#只读-mcp-接入) · [本地构建](#本地构建与开发) · [架构与文档](#技术架构与文档) · [演进路线](#演进路线)

</div>

---

随手记和网页剪藏常常「只进不出」，而直接交给 AI 整理又容易出现幻觉、静默覆盖人工笔记，或把知识锁死在私有数据库里。

**Wikra** 以本机 Markdown 文件夹为唯一事实源，与 Obsidian 共用同一套目录和双链格式。你可以在任意窗口秒记灵感、收藏长文并勾选重点段落，由本地引擎驱动 AI 做多页增量编译、逐字核验原文出处、按批次可撤销落盘，并把沉淀好的知识通过内置问答与本地只读 `stdio` MCP 复用到 Claude Code、Codex 等外部 Agent 中。

## 核心闭环与工程底线

```mermaid
flowchart LR
    A["随手记 / 网页剪藏"] --> B["raw/ 只读原件"]
    B --> C["60s 合批缓冲 / 选段划重点"]
    C --> D["多页增量编译 + 逐字短引核验"]
    D --> E["wiki/ 知识页 & 可撤销流水"]
    E --> F["总览 / 全高编辑 / 冲突裁决 / 主动回忆"]
    E --> G["应用内 AI 问答 & wikra-mcp / SKILL.md"]
```

- **100% 兼容 Obsidian，零迁移接入**：不改造原文件格式，不搬移存量目录，不常驻锁死工作区目录；可随时用 Obsidian 打开同一份本地 Markdown。
- **原文只读留证**：`raw/` 原件落盘后绝不自动改写；知识页中的每条引用均在写盘前与原文做一跳逐字短引核验，未通过核验的断言不入库。
- **人工区保护与批量可撤销**：尊重 `<!-- wikra-protect:start/end -->` 手动保护区间；改写前执行轻量哈希校验，所有 AI 变更记录写前快照并支持一键回滚。
- **凭据不落盘**：模型与 OpenViking API Key 仅保存于 Windows 凭据管理器，绝不写入知识库文件、SQLite、日志或前端持久化状态。
- **离线渲染与反 XSS**：内置离线字体与安全 Markdown 渲染器，禁止执行脚本、不自动加载未授权远端图片，同时支持工作区本地相对路径图片。

## 核心功能

### 1. 总览工作台（默认首屏）
- **双主题精密界面**：黑曜深色（Slate）与素瓷浅色（Paper）双主题，零后台空转动画。
- **对称 3D 知识漫游与逐字核验抽屉**：快速翻阅核心知识页，直接对照 1 跳原文短引与来源脉络。
- **整理热力图与健康巡检**：18 周 GitHub 风格本地日历整理热力图、内联分歧裁决与健康检查切换、可撤销整理流水、待提炼收件箱，以及只读 MCP 状态与一键复制配置。

### 2. 原位接入存量 Obsidian 库与四分区治理
- 支持新建标准知识库，或原位接入已有 Obsidian Vault（向下兼容历史 `.flash-marking-down/` 状态目录）。
- 通过 `.wikra/config.json` 定义四分区优先级：**`Exclude > Raw > Wiki / Human`**，内置引导式「目录角色映射」和可按页撤销的「元信息补齐」，明确隔离个人私密目录、只读原文区与 AI 可整理知识区。

### 3. 统一知识库阅读与全高编辑体验
- 多级折叠目录树同树浏览知识页与原文，支持按文档类型筛选与多词检索（覆盖中英文边界与 CJK trigram）。
- **全高铺满编辑画布**：`Ctrl+E` 一键切换「阅读 / 编辑」并支持「适读宽 / 铺满宽」；内置实用 Markdown 工具栏（撤销/重做、H1–H3、粗体/斜体/删除线/行内代码、无序/有序/待办列表、引用、代码块、分割线、链接、`[[ 双链` 即时补全、表格）与常用快捷键（`Ctrl+B` / `Ctrl+I` / `Ctrl+Shift+X`）。
- **左右分屏实时预览与原文对照**：编辑态一键开启实时预览；阅读态支持一跳原文分屏核验、反链查看，以及一键用 Obsidian 打开当前文件。

### 4. 全局秒记浮窗与 60s 合批缓冲
- 全局快捷键（默认 `Win+Alt+N`，可切换 `Ctrl+Alt+N` / `Ctrl+Alt+M`）在任意窗口热唤出复用浮窗。
- 面向中文写作细节优化：IME 组词期四级 `Esc` 保护、草稿防抖落盘、`requestId` 防双击重复保存、列表回车自动续行与写盘失败防死锁逃生出口。
- 保存时可选「仅存原文 / 入 60s 合批缓冲 / 立即整理」，遵循全局自动整理开关。

### 5. 收件箱剪藏与选段提炼
- 粘贴网页 URL 或文本即不可变落盘至 `raw/clips/`；抓取请求遵循系统代理并兼容 Clash TUN Fake-IP，同时拦截内网地址与异常重定向。
- 遇到登录墙或抓取受限时自动降级为链接收据，支持手动补全正文。
- 支持段落级划重点，按需选择「仅提炼重点 / 全篇整理 / 仅存档」，编译前推荐相关知识页。

### 6. 多页增量编译、混合巡检与主动回忆
- **多页增量编译**：结合 SQLite FTS5 与邻域路由同时更新多张相关知识页，自动维护 `[[wikilinks]]`、`wiki/index.md` 与 `wiki/log.md`。
- **混合健康巡检与冲突裁决**：0-Token 结构 Lint（断链、孤岛页、元数据缺失等）叠加定向语义查重/矛盾巡检；存在观点分歧时提供三选一对比裁决。
- **主动回忆（「让我讲一遍」）**：3 步遮答式回顾练习，确认后将你的理解沉淀至对应知识页的 `## 我的理解` 段落。

### 7. 应用内 AI 问答与双源召回
- 右侧 AI 问答面板自动结合当前打开页与双向 1 跳关联页流式回答。
- 支持本地 FTS5 检索与可选 OpenViking 记忆服务双源召回，并可将问答结论经原文核验后存为知识页。

## 知识库目录约定

新建标准知识库时，Wikra 采用以下透明、无锁定的目录结构：

```text
<vault-root>/
├── SCHEMA.md                 # 知识库风格与编译规则（可选）
├── SKILL.md                  # 导出给 Coding Agent 的检索技能（按需生成）
├── raw/                      # 原文区（AI 只读，绝不自动改写）
│   ├── notes/                # 全局秒记默认保存目录
│   └── clips/                # 收件箱剪藏与粘贴长文原件
├── wiki/                     # 知识区（AI 增量编译 + 人工共创）
│   ├── concepts/             # 概念页
│   ├── entities/             # 实体页
│   ├── decisions/            # 决策页
│   ├── syntheses/            # 综合页
│   ├── index.md              # 自动维护的知识目录
│   └── log.md                # 自动维护的整理日志
└── .wikra/                   # 本地状态目录（不污染 Markdown 正文）
    ├── config.json           # 四分区目录映射与 MCP 原文授权白名单
    └── state.sqlite          # FTS5 索引、整理流水、写前快照与冲突记录
```

> 接入存量 Obsidian 库时无需按上述路径搬迁文件，只需在应用内完成一次目录角色映射即可原位工作。

## 只读 MCP 接入

项目附带独立的只读 `stdio` MCP 服务端 **`wikra-mcp.exe`**（支持 MCP 协议 `2025-11-25`、`2025-06-18`、`2025-03-26`），可通过 `--vault <绝对路径>` 参数或 `WIKRA_VAULT` 环境变量指定知识库。

### 开放的工具与资源

| 类别 | 名称 | 说明 |
|---|---|---|
| Tool | `search` | 检索知识库（支持多词与中英文边界查询） |
| Tool | `read_page` | 按路径或标题读取知识页正文、Frontmatter、引文清单、反链及待核对冲突提醒 |
| Tool | `get_evidence` | 传入 `citationRef` 核验原文短引并返回 `verified` 状态与授权上下文 |
| Resource | `wikra://vault/schema` | 读取知识库 `SCHEMA.md` 约定 |
| Resource | `wikra://vault/index` | 读取知识库目录索引 |

### 客户端配置示例

应用内「总览」和「设置 → Agent 与 MCP」可直接一键复制指向本机路径的配置片段，也可手动配置：

**Claude Code CLI**
```powershell
claude mcp add --transport stdio wikra -- 'C:\path\to\wikra-mcp.exe' --vault 'C:\path\to\your-vault'
```

**通用 MCP 客户端（JSON）**
```json
{
  "mcpServers": {
    "wikra": {
      "command": "C:\\path\\to\\wikra-mcp.exe",
      "args": ["--vault", "C:\\path\\to\\your-vault"]
    }
  }
}
```

**Codex（`config.toml`）**
```toml
[mcp_servers.wikra]
command = "C:\\path\\to\\wikra-mcp.exe"
args = ["--vault", "C:\\path\\to\\your-vault"]
```

### 隐私隔离与 Skill 导出
- **Fail-Closed 默认保护**：外部 Agent 默认只能访问 Wiki 区知识页及其页内短引；`raw/` 原文目录默认拒绝读取，须在 Wikra 中按目录显式授权后方可访问。若 `.wikra/config.json` 损坏或缺失，服务端直接拒绝读取。
- **一键导出 `SKILL.md`**：可在应用内生成/更新工作区根目录的 `SKILL.md`（`name: wikra-lookup`），指导外部 Agent 按「检索 → 读页查冲突 → 核验短引」的标准流程查证知识。

## 本地构建与开发

### 环境要求

| 依赖 | 版本要求 |
|---|---|
| 操作系统 | Windows 10 / 11 |
| 原生构建链 | Visual Studio Build Tools（MSVC C++）+ Microsoft Edge WebView2 Runtime |
| Node.js | `^22.18.0` 或 `>= 24.12.0` |
| Rust | `>= 1.92`（Edition 2024） |

### 克隆、构建与运行（PowerShell）

```powershell
git clone https://github.com/tommyxst/wikra.git
cd wikra

# 1. 安装前端依赖（遵循锁文件）
npm ci --ignore-scripts

# 2. 类型检查与前端构建
npm run build

# 3. Rust 代码格式与测试套件
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo test --manifest-path src-tauri/Cargo.toml --locked

# 4. 构建桌面端 wikra.exe 与独立 MCP 服务端 wikra-mcp.exe
cargo build --manifest-path src-tauri/Cargo.toml --bin wikra-mcp --locked
npm run tauri build -- --debug --no-bundle -- --locked

# 5. 启动应用（建议先使用临时测试目录验证）
.\src-tauri\target\debug\wikra.exe
```

### 模型与可选记忆服务

- **模型接入**：支持任意 OpenAI 兼容端点（`/v1/chat/completions` 与 `/models`），公网端点强制使用 HTTPS，本机与局域网端点允许 HTTP。
- **OpenViking 记忆协同（可选）**：可在设置中开启 OpenViking 服务作为补充召回与记忆协同通道，不配置亦可 100% 离线/单机运行本地知识库。

## 技术架构与文档

### 核心技术栈与目录结构

| 层级 | 技术栈 | 主要代码位置 |
|---|---|---|
| 前端工作台与编辑器 | Vue 3.5 · TypeScript 5.9 · Vite 8 · CodeMirror 6 | `src/windows/`、`src/components/wikra/`、`src/editor/` |
| 桌面壳层与业务命令 | Tauri 2.12 · Rust · 60s 合批 Worker | `src-tauri/src/wikra_commands.rs`、`src-tauri/src/hotkeys.rs` |
| 知识存储、编译与检索 | Bundled SQLite（`rusqlite` + FTS5 trigram）· `reqwest` | `src-tauri/src/storage/wikra/`、`src-tauri/src/vault_config.rs` |
| 只读 MCP 服务端 | 原生 Rust `stdio` JSON-RPC 2.0 独立二进制 | `src-tauri/src/mcp.rs`、`src-tauri/src/bin/wikra_mcp.rs` |
| Windows 系统集成 | 全局热键、前台焦点、凭据管理器（严格收口） | `src-tauri/src/platform/` |

### 设计规格与文档索引

| 文档 | 内容概览 |
|---|---|
| [产品定义书（v2.0）](docs/v2-redesign/PRODUCT-DEFINITION-v2.md) | 第一性原理定位、核心支柱与 Vault 契约 |
| [需求设计 PRD（v2.0）](docs/v2-redesign/REQUIREMENTS-PRD-v2.md) | 功能模块、分层自治、双记忆协同与演进规划 |
| [冻结接口契约与验收标准（v2.0）](docs/v2-redesign/INTERFACE-CONTRACTS-AND-ACCEPTANCE-v2.md) | 主工作台前后端契约与验收基线 |
| [P0 接口契约与验收标准](docs/v2-redesign/INTERFACE-CONTRACTS-AND-ACCEPTANCE-P0.md) | 多页增量编译引擎、混合 Lint 与只读 MCP 契约 |
| [P0.5 接口契约与验收标准](docs/v2-redesign/INTERFACE-CONTRACTS-AND-ACCEPTANCE-P05.md) | 存量 Obsidian 库四分区原位接入与元数据补齐契约 |
| [UI 设计规格书（v2.0）](docs/v2-redesign/ui-design/UI-DESIGN-SPEC-v2.md) | Slate / Paper 双主题视觉系统与交互规范 |
| [多模型方案比对记录](docs/v2-redesign/MULTI-MODEL-SYNTHESIS.md) | 架构与产品关键取舍的评审依据 |
| [历史 v1.0 规格与 ADR](SPECIFICATION.md) | 早期版本规格及 [ADR-01](docs/spec/adr-01-options.md) / [ADR-02](docs/spec/adr-02-model-and-memory.md) 归档 |

## 演进路线

- [x] **v2.0 基础工作台**：三栏统一工作台、全局秒记与 60s 合批缓冲、Readwise 风格收件箱、主动回忆与双源 AI 问答
- [x] **P0 增量编译与开放复用**：多页增量编译、一跳逐字短引硬核验、混合 Lint、`[[` 双链补全、本地只读 `stdio` MCP 与 `SKILL.md` 导出
- [x] **P0.5 存量 Obsidian 原位接入**：`.wikra/config.json` 四分区治理、引导式目录角色映射与可撤销元信息补齐
- [x] **总览工作台与全高编辑器**：Monolith 视觉总览首页（3D 漫游、1 跳来源脉络、18 周整理热力图、内联裁决）与全高 Markdown 工具栏/分屏预览编辑体验
- [ ] **P1 决策演进与替代链**：决策记录状态演进、历史决策 Supersede 追踪与复盘视图
- [ ] **P2 Wiki 反向生成 Agent 资产**：从高可信知识页定向编排可复用规则、提示词与项目 Skill
- [ ] **P3 OpenViking 双脑深度协同**：跨会话任务记忆沉淀与个人知识库轻整理闭环

## License

本项目基于 [MIT License](LICENSE) 开源。
