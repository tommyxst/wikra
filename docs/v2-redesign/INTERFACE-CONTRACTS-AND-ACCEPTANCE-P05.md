# Wikra P0.5 冻结接口契约与验收标准

- **状态**：**FROZEN（已冻结）** — 前后端并行实施以此文件为唯一契约权威
- **日期**：2026-11-30
- **上游依据**：
  - [P0.5 双轨方案逐条比对与统一合成定稿（D1–D3 全选 A）](P05-TWO-WAY-SYNTHESIS.md)
  - [P0.5 增量 UI 设计规格书（Rev.1.1 · VERDICT: PASS）](ui-design/P05-UI-SPEC.md)
  - [P0.5 双主题交互原型](ui-design/Wikra-P05-Preview.html)
- **硬红线（不可突破）**：
  1. **零编译 Prompt 变更**（`organize/edit_ops.rs` 的 `ROUTE_PROMPT` / `OPS_PROMPT` 零修改）；
  2. **零 SQLite Schema 新表**（维持 `SCHEMA_VERSION = 8`）；
  3. **零新增/升级外部依赖**（`Cargo.lock`、`package.json`、`package-lock.json` 均不得改动）；
  4. **物理搬迁为 Non-Goal**（不移动目录、不改名文件、不重写全库双链或附件）；
  5. **遵循 `AGENTS.md` 务实底线**：禁止 `SQLITE_OPEN_NOFOLLOW` 或一刀切拒绝符号链接/Junction，禁止把编辑器锁死为只读。

---

## 一、磁盘配置文件 `.wikra/config.json` 契约

### 1.1 状态目录与配置文件路径规则
1. `WorkspaceFiles::open_layout`（`src-tauri/src/workspace.rs`）：
   - 若 `.wikra/state.sqlite` 存在 → 状态目录为 `.wikra`；
   - 否则若 `.flash-marking-down/state.sqlite` 存在 → 状态目录维持 `.flash-marking-down`（避免旧库手工创建 `.wikra/config.json` 时丢失旧数据库）；
   - 否则默认状态目录为 `.wikra`。
2. `WorkspaceFiles::config_path(&self) -> PathBuf`：
   - 若 `<vault>/.wikra/config.json` 存在 → 读写该文件；
   - 否则读写 `self.state_dir().join("config.json")`（新库为 `.wikra/config.json`，旧库为 `.flash-marking-down/config.json`）。
3. **惰性零写盘与单一真相源**：
   - 打开已有目录且无 `config.json` 时**不自动创建 `config.json`**（零侵入）；
   - `init_standard_vault`、`save_vault_config`、`update_workspace_dirs`、`set_mcp_raw_allow` 通过 `workspace::atomic_write` 原子落盘 `config.json`，并在 SQLite `workspace_settings` 写入标记 `vault_config_migrated = '1'`，**退役**向 SQLite 双写 `raw_dir` / `capture_dir` / `mcp_raw_allow`；
   - 存在合法 `config.json` 时以 JSON 为唯一真相源：`Storage::open` / `resume_workspace` 以 `config.json.capture_dir` 为准，绝不被应用级 `settings.json.lastCaptureDir` 覆盖；
   - **`wikra-mcp.exe` 绝对只读**：永不创建 `.wikra/`、`config.json`、`state.sqlite` 或迁移标记。

### 1.2 JSON 结构（磁盘 `snake_case`，IPC 转 `camelCase`）

```json
{
  "version": 1,
  "wiki_roots": ["wiki"],
  "raw_dirs": ["raw"],
  "human_dirs": [],
  "exclude_dirs": [".git", ".obsidian", ".trash"],
  "capture_dir": "raw/notes",
  "clips_dir": "raw/clips",
  "new_page_dir": null,
  "type_dirs": {
    "concept": "wiki/concepts",
    "entity": "wiki/entities",
    "decision": "wiki/decisions",
    "synthesis": "wiki/syntheses"
  },
  "schema_path": "SCHEMA.md",
  "index_path": "wiki/index.md",
  "log_path": "wiki/log.md",
  "mcp_raw_allow": []
}
```

- `version` 必为 `1`，否则判定 `corrupt`。
- 其余字段支持 `#[serde(default)]` 容错手写（`clips_dir` 缺省派生 `{raw_dirs[0]}/clips` 或 `{capture_dir}/clips`）；未知顶层键记录至 `diagnostics` 而非整库拒载。
- **不包含 `skill_path`**（固定 Vault 根 `SKILL.md`）；**不包含 `raw_origins`**（D2-A）。
- 路径单次规范化：`\` → `/`，去首尾空格、前导 `./` 与 `/`、尾随 `/`、合并 `//`；比较用小写完整路径段前缀匹配，回写保留原始大小写。拒绝绝对路径、盘符、UNC、`..`、设备名、ADS 及 `.wikra`/`.flash-marking-down` 段。

### 1.3 五种配置状态与 D1-A `fail-closed` 矩阵

| `configStatus` | 判定条件 | 桌面行为 | MCP 行为（DB 正常 / `files_only` 一致） |
|---|---|---|---|
| `"configured"` | 存在且合法的 `config.json` | 完整启用（按四分区） | 仅暴露 `Zone::Wiki && !is_meta` + 合法授权的 `Zone::Raw`（`mcp_raw_allow`） |
| `"standard_default"` | 无 `config.json`、无 `vault_config_migrated=1`、磁盘存在 `wiki/` | 标准默认布局（兼容读取旧 SQLite 三键） | 仅白名单暴露 `wiki/`（`files_only` 强制 `mcp_raw_allow = []`；DB 正常读取有效旧 `mcp_raw_allow`） |
| `"sidecar"` | 无 `config.json`、无 `vault_config_migrated=1`、磁盘无 `wiki/` | `wiki_roots = []`，原有目录全归 `Human` 只读，顶部显示非阻塞旁挂引导条 | **0 文件暴露**（`search` 空、`read_page`/`get_evidence` 拒） |
| `"corrupt"` | `config.json` 存在但解析或校验失败 | 不崩不锁死、保留浏览与正文复制、暂停 AI 写入与补齐、顶部温和警示条 + 修复入口 | **严格全拒**（仅保留 `initialize`/`ping`/`tools/list` 握手） |
| `"migrated_missing"` | DB 有 `vault_config_migrated=1` 但 `config.json` 缺失 | 同 `corrupt`（独立缺失修复横幅） | **严格全拒**（防删配置绕过 `exclude_dirs`） |

---

## 二、四分区权限模型与核心语义契约

### 2.1 四分区嵌套优先级（严格冻结）
`enum Zone { Exclude, Raw, Wiki, Human }`（JSON 字符串 `"exclude" | "raw" | "wiki" | "human"`）

裁决算法 `VaultConfig::classify(rel_path: &str) -> Zone`：
1. **硬排除最高优先**：命中系统保留目录（`.wikra`、`.flash-marking-down`、`.git`、`.obsidian`、`.trash`）或任一 `exclude_dirs` 祖先 → **`Zone::Exclude`**（子目录不可反豁免）。
2. **原料次高优先**：命中任一 `effective_raw_dirs`（`raw_dirs ∪ {capture_dir, clips_dir}`）祖先 → **`Zone::Raw`**（不可在 `Raw` 下反向划出 `Wiki` 或 `Human`）。
3. **`Wiki` 与 `Human` 最长前缀匹配（LPM）**：在 `wiki_roots` 与 `human_dirs` 中取规范化路径最长者；若路径完全相同（手改冲突），保守取 `Human`。
4. **未命中兜底**：**`Zone::Human`**（根目录散落文档如 `README.md`/`AGENTS.md` 默认 `Human`）。
5. **桌面 DB 保护叠加**：桌面端 `Catalog::load_from` 中，非 `Exclude` 文件若登记于 `notes`（`draft_id <> 'manual'`）或 `inbox_items`，强制归 `Zone::Raw`。
6. **双路径防越界**：扫描、读盘、写盘、读图片同时核对逻辑相对路径与 `canonicalize()` 真实相对路径；任一越界或命中 `Exclude` 即拒绝；写盘要求双路径均满足目标分区。

### 2.2 精确元文件、新页落点与 `created_at`
1. **`is_meta_path(rel_path)`**：仅精确匹配（小写 `/`）配置的 `schema_path`（无配置时兼容 `"SCHEMA.md"` / `"wiki/SCHEMA.md"`）、`index_path`（若 `Some`）、`log_path`（若 `Some`）及根 `"SKILL.md"`。子目录同名 `index.md` / `log.md` / `SKILL.md` 为普通页。
2. **新页落点解析**：`type_dirs[kind]` → `new_page_dir` → 标准默认态 `wiki/{concepts|entities|decisions|syntheses}` → `None`（未配置落点时禁止 AI 自动建新页，仍可更新已有合格 Wiki 页）。
3. **`created_at` 修正**：彻底移除 `created_filetime` 回退及 `MarkdownEntry.created_filetime`。解析顺序：Frontmatter `created`（兼容读 `createdAt`）→ 文件名 stem 开头合法公历 `YYYY-MM-DD`（严格校闰年与月天数，拒绝 `2026-02-30`，第 11 位须为结束或非数字分隔符）→ `None`。剪藏 `saved_at` 与快记 `captured_at` 独立保持事件时间语义。
4. **全仓隐蔽通道权限闭环**：`workspace.rs`、`storage.rs`、`storage/search.rs`（含并发扫描发布前核配置版本）、`storage/wiki.rs`、`storage/m2_answer.rs`、`storage/wikra/{documents,inbox,lint,agent}.rs`、`storage/wikra/organize/{route,edit_ops,apply,recall,buffer}.rs`、`wikra_commands/buffer_worker.rs`、`m2_commands.rs`、`capture_commands.rs`、`desktop_commands.rs`、`mcp.rs` 均须走同一 `VaultConfig` 权限边界，确保 `Exclude` 不入索引/不读盘/不进问答/不发模型/不进 MCP，`Human` 不进 AI 写入/不进 Lint/不发模型/不进 MCP。
5. **MCP `get_evidence` 与热感知**：
   - 保持 P0 D3-A：`Zone::Wiki` 页引用未授权 `Zone::Raw` 仍核验 `verified` 并返页内 `quote`、`reason: "raw 未授权"`，不返上下段；**但 `documents.rs:441` 读盘前必须先拦截 `Exclude`**，命中 `Exclude` 零触盘返回 `verified: false, reason: "原文缺失"`。
   - `Server::view` 每次 `tools/call` / `resources/read` 实时只读 `config.json` 原始字节，缓存键升级为 `(排序 Vec<(String, i64, u64)>, config_bytes, db_available)`，保证等长改名、撤权、新增排除下一请求即时生效。

---

## 三、冻结 IPC 命令与 DTO 契约

### 3.1 既有 DTO 增量扩展（100% 向后兼容）

1. **`OpenedWorkspaceDto`**（`src-tauri/src/dto.rs` / `src/m2.ts` `OpenedWorkspace`）新增字段：
   - `configStatus: VaultConfigStatus`
   - `configPath: string`
   - `configError: string | null`
   - `wikiRoots: string[]`
   - `rawDirs: string[]`
   - `newPageDir: string | null`
2. **`LibraryDocSummaryDto`** 新增 `zone: 'wiki' | 'human'`；**`DocumentDetailDto`** 新增 `zone: 'wiki' | 'human' | 'raw'`；**`LibraryTreeDto`** 保留 `rawDir: string`，新增 `wikiRoots: string[]`、`rawDirs: string[]`、`humanDirs: string[]`。
3. **`AgentIntegrationDto`** 保留全部既有字段（`rawDirs: RawDirOptionDto[]` 维持授权选项语义），新增：
   - `configStatus: VaultConfigStatus`
   - `wikiRoots: string[]`
   - `rawRoots: string[]`
   - `excludeDirs: string[]`
   - `schemaPath: string | null`
   - `indexPath: string | null`
4. **`pick_workspace_folder`**：`kind` 参数扩展为 `'root' | 'capture' | 'raw' | 'subdir'`（`'subdir'` 选择库内任意子目录并返回相对 `/` 路径）。
5. **既有 `update_workspace_dirs` 与 `set_mcp_raw_allow`**：复用同一 `VaultConfig` 写入器作局部更新，仅修改自己负责的字段（并更新 `config.json` 与 `vault_config_migrated=1`），不覆盖其他角色配置。

### 3.2 新增 5 个冻结 IPC 命令（注册于 `src-tauri/src/lib.rs`）

#### 1) `get_vault_config(session: String) -> VaultConfigStateDto`
- **零递归触盘**：仅列出库根直接一级子目录名 `topLevelDirs`（排除系统保留目录），并仅从 SQLite `notes`（非手工）与 `inbox_items` 聚合 `registeredRawDirs: { path, count }[]`。
- 即使处于 `corrupt` 或 `migrated_missing` 态也必须成功返回（携带 `diagnostics`），确保用户随时可打开弹窗修复。

```ts
export type VaultZone = 'exclude' | 'raw' | 'wiki' | 'human'
export type VaultConfigStatus =
  | 'configured'
  | 'standard_default'
  | 'sidecar'
  | 'corrupt'
  | 'migrated_missing'

export interface VaultTypeDirs {
  concept?: string | null
  entity?: string | null
  decision?: string | null
  synthesis?: string | null
}

export interface VaultConfig {
  version: number
  wikiRoots: string[]
  rawDirs: string[]
  humanDirs: string[]
  excludeDirs: string[]
  captureDir: string
  clipsDir: string
  newPageDir: string | null
  typeDirs: VaultTypeDirs
  schemaPath: string | null
  indexPath: string | null
  logPath: string | null
  mcpRawAllow: string[]
}

export interface RegisteredRawDir {
  path: string
  count: number
}

export interface VaultConfigState {
  configStatus: VaultConfigStatus
  configPath: string
  revision: string
  config: VaultConfig
  topLevelDirs: string[]
  registeredRawDirs: RegisteredRawDir[]
  diagnostics: string[]
}
```

#### 2) `scan_vault_mapping(session: String, draftExcludes: Vec<String>, inspectDirs?: Vec<String>) -> VaultMappingScanDto`
- 只读启发式扫描，**先剪枝 `draftExcludes` 与系统保留目录再读取**（被排除目录绝不统计篇数、不展开子目录、不读文件头）。
- 识别 4 类风险：`mixed_directory`（混放）、`duplicate_stem`（重名如多 `README.md`）、`domain_bucket_subdirs`（领域分桶，自动建议 `newPageDir = "<dir>/_wikra"`）、`nested_schema_found`（非根 `SCHEMA.md`）。

```ts
export type VaultLayoutRiskKind =
  | 'mixed_directory'
  | 'duplicate_stem'
  | 'domain_bucket_subdirs'
  | 'nested_schema_found'

export interface VaultLayoutRisk {
  kind: VaultLayoutRiskKind
  label: string
  detail: string
  samples: string[]
}

export interface VaultDirCandidate {
  path: string
  parentPath: string | null
  depth: number
  excludedByDraft: boolean
  mdCount: number | null
  nonMdCount: number | null
  suggestedZone: VaultZone
  reason: string
  risks: VaultLayoutRisk[]
  suggestedTypeDir: 'concept' | 'entity' | 'decision' | 'synthesis' | null
  suggestedNewPageDir: string | null
}

export interface VaultMappingScan {
  dirs: VaultDirCandidate[]
  rootMdCount: number
  schemaCandidates: string[]
  recommendedConfig: VaultConfig
}
```

#### 3) `save_vault_config(session: String, expectedRevision: String, config: VaultConfig) -> VaultConfigStateDto`
- **版本并发校验**：当前磁盘 `revision != expectedRevision`（允许 `"none"` 对应首次建文件）→ 返回 `AppError` `code = "VERSION_CONFLICT"`。
- **合法性校验**：互斥角色冲突、`captureDir`/`clipsDir` 有效分区非 `raw`、非空 `newPageDir`/`typeDirs.*`/`indexPath`/`logPath` 有效分区非 `wiki`、`schemaPath` 落入 `raw`/`exclude`、四元文件重名占位 → 返回 `AppError` `code = "INVALID_INPUT"`。
- **D2-A 历史已登记原件冲突校验**：若 SQLite `notes`（非手工）或 `inbox_items` 中存在已登记原件按新配置落入 `Zone::Wiki`（未被 `rawDirs`/`captureDir`/`clipsDir` 覆盖）→ 返回 `AppError` `code = "RAW_ORIGIN_CONFLICT"` 并在 `safeMessage` 列出冲突目录（前端同时可据 `registeredRawDirs` 做保存前即时拦截与一键恢复）。
- 原子写盘、写 `vault_config_migrated = '1'`、更新内存 `Arc<RwLock<LoadedVaultConfig>>`、同步清理索引中被新排除的文档，返回最新 `VaultConfigStateDto`。

#### 4) `preview_vault_metadata(session: String, scope?: String) -> MetadataBackfillPreviewDto`
- **D3-A 严格范围**：仅扫描有效 `wiki_roots`（若传入 `scope` 则限定该 `wiki_root` 下）内的普通非 meta `.md`。
- `type` 仅当页面所在目录命中**唯一** `type_dirs` 映射且原页无 `type`/`doctype` 时给出建议；无唯一映射且缺 `type` 时，列入 `missingManualNotes`（`"未自动推断类型（需人工按页补充）"`），绝不猜或强塞默认 `concept`。
- `created` 仅当原页无 `created`/`createdAt` 且文件名以合法公历 `YYYY-MM-DD` 开头时给出建议；否则列入 `missingManualNotes`（`"无可推断日期（留空，不采用文件修改时间）"`）。
- 跳过 `blocked()`（`unclosed_block`）、`wikra-managed: false`（`managed_false`）及含引号键/合并键/重复键等复杂 YAML（`complex_yaml`）。
- 零写盘；返回 `beforeHead` 与 `afterHead` 供前端渲染局部行级 Diff（含无现有 Frontmatter 页新增 `---` 块的情况）。

```ts
export interface MetadataFieldSuggestion {
  field: 'type' | 'created'
  value: string
  reason: string
}

export interface MetadataBackfillPage {
  path: string
  title: string
  wikiRoot: string
  expectedHash: string
  hasFrontmatter: boolean
  hasBom: boolean
  lineEnding: 'crlf' | 'lf'
  hasCommentsOrCustomFields: boolean
  suggestions: MetadataFieldSuggestion[]
  missingManualNotes: string[]
  beforeHead: string
  afterHead: string
}

export interface MetadataManualPage {
  path: string
  title: string
  wikiRoot: string
  notes: string[]
}

export interface MetadataSkippedPage {
  path: string
  title: string
  wikiRoot: string
  reasonKind: 'unclosed_block' | 'managed_false' | 'complex_yaml'
  reasonLabel: string
  detail: string
}

export interface MetadataBackfillPreview {
  configRevision: string
  wikiRoots: string[]
  candidates: MetadataBackfillPage[]
  manualOnly: MetadataManualPage[]
  skipped: MetadataSkippedPage[]
}
```

#### 5) `apply_vault_metadata(session: String, configRevision: String, selections: Vec<MetadataBackfillSelectionDto>) -> MetadataBackfillApplyResultDto`
- 前端仅传 `{ path, expectedHash, fields: ('type' | 'created')[] }`，后端重新校验 `configRevision`、分区权限、哈希并重新推导字段值。
- 任意选中页在磁盘被修改、失去 `Wiki` 权限、或 `configRevision` 变化 → **整批零写入**并返回 `AppError` `code = "VERSION_CONFLICT"`（消息指明被改页面标题/路径）。
- 字节保真插入（保留 UTF-8 BOM、CRLF/LF、注释、缩进、嵌套字段、插件属性与正文），经 `Action::FillFrontmatter` + `MarkdownBatch` + 常规 `wikra_changesets`（`trigger = "原位元信息补齐"`）落盘；幂等无变更时返回 `{ changeset: null, updatedCount: 0 }`。

```ts
export interface MetadataBackfillSelection {
  path: string
  expectedHash: string
  fields: Array<'type' | 'created'>
}

export interface MetadataBackfillApplyResult {
  changeset: ChangesetItem | null
  updatedCount: number
}
```

---

## 四、验收标准与门禁矩阵

### 4.1 后端自动化验收（全部须通过 `cargo test --locked`）
1. **配置与四分区单测**：`version != 1` / JSON 损坏 / 未知键诊断；`Exclude > Raw > LPM(Wiki, Human) > Human` 嵌套裁决；Windows `\` / 大小写 / 越界 / Junction 指向 `Exclude` 拦截；`open_layout` 兼容 `.flash-marking-down/state.sqlite`；跨库不串 `capture_dir`。
2. **合成 `outter-brain` 拓扑全链路集成测试**：
   - 含 `00-inbox/`、`10-people/`、`20-projects/`（混放 + 多个 `README.md`）、`30-decisions/`（`2026-07-01-...`）、`50-work/work-weekly/`、`70-knowledge/<领域>/`（含 `70-knowledge/SCHEMA.md` + `70-knowledge/drafts/`）、`90-raw/`、`output/`、`99-private/`；
   - 验旁挂默认 0 写盘与 MCP 0 暴露 → `scan_vault_mapping` 先排除 `99-private` 零读取并检出 4 类风险 → `save_vault_config` 校验 D2-A 历史原件拦截与成功保存 → 编译注入 `70-knowledge/SCHEMA.md`、`30-decisions/` 强制待审、新 concept 落 `70-knowledge/_wikra/`、L1 Lint 只扫 `Wiki`、排除目录即时清出 FTS 且并发扫描不回流、后台队列/旧问答不泄私密内容。
3. **原位元信息体检与补齐测试**：
   - D3-A：`30-decisions/` 补 `type: decision` + `created: 2026-07-01`，`70-knowledge/` 不猜 `type` 仅进 `manualOnly`；无日期留空不造假；非法公历如 `2026-02-30` 拒绝；
   - 保真测试：无 Frontmatter 新增 `---` 块、BOM + CRLF + `# 注释` + 插件嵌套字段零破坏、复杂 YAML/保护块/`wikra-managed: false` 正确跳过；
   - 外部修改整批零写入；幂等重跑零新建 Changeset；`revert_changeset` 完整/部分按页撤销。
4. **真实 `wikra-mcp.exe` stdio 集成测试（`src-tauri/tests/wikra_mcp_stdio.rs`）**：
   - D1-A 全矩阵：DB 正常 / `files_only` / `corrupt` / `migrated_missing` / 无配置 `sidecar`（0 暴露）/ 无配置标准 `wiki/`；
   - `get_evidence` 命中 `Exclude` 零触盘，命中未授权 `Raw` 保留 `verified: true` 与 `context: "quote"`；
   - 同一常驻 stdio 会话内动态修改 `config.json`（授权 → 撤权 → 新增排除 → 删减知识根 → 写坏 JSON → 恢复 JSON），验证下一请求毫秒级生效且磁盘零写入。
5. **既有 4 处预期受影响测试对齐更新**：
   - `tests/wikra_mcp_stdio.rs`（`notes-obsidian/Arch.md` 未绑定拒读、绑定后可读）
   - `p0_tests.rs:774`（`wiki/SKILL.md` 不再误判元文件，改用根 `SKILL.md`）
   - `p0_tests.rs:652-708`（`Operations.md` 补近期 `created`，另增无日期报 `orphan` 测试）
   - `tests.rs:107-202`（`Topics/summary.md` 拆分未绑定 `human` + 绑定 `wiki` 断言）

### 4.2 前端与桌面构建验收
1. 严格遵循 `P05-UI-SPEC.md`（Rev.1.1）与 Review N1–N5 及 2 条开发期提示（非空自动展开时隐藏无意义收起按钮、顶部旁挂关闭按钮可精简为「暂不配置（本次隐藏）」），零工程黑话、零硬编码色值、Slate/Paper 双主题完整可用。
2. 必过构建门禁：
   - `npm run build`（`vue-tsc --noEmit && vite build` 零错误）
   - `cargo fmt --manifest-path src-tauri/Cargo.toml --check`（退出码 0）
   - `cargo test --manifest-path src-tauri/Cargo.toml --locked`（全部单测 + 实进程 MCP 集成测试 0 失败、0 警告）
   - `cargo build --manifest-path src-tauri/Cargo.toml --bin wikra-mcp --locked` 与 `npm run tauri build -- --debug --no-bundle -- --locked`（产出 `wikra.exe` 与 `wikra-mcp.exe`）
   - `Cargo.lock`、`package.json`、`package-lock.json` 零修改。
