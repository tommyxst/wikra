# Wikra P0.5 双轨方案逐条比对与统一合成定稿

- **编写日期**：2026-11-29
- **基线版本**：`main` HEAD `66df89e`（Wikra v2.0 + P0）
- **参与双轨**：
  - **Track A**：`gemini-4-neon-xhigh`（内置只读子代理）
  - **Track B**：`gpt-6.2-astra` `xhigh`（本机 Codex CLI 只读沙箱，经用户确认方案 1 替代余额不足的 Claude Code 通道）
- **总控合成与源码核验**：逐项对照实时源码（`workspace.rs`、`storage.rs`、`search.rs`、`documents.rs`、`organize/{route,edit_ops,apply,recall,buffer}.rs`、`lint.rs`、`agent.rs`、`mcp.rs`、`tests.rs`、`p0_tests.rs`、`wikra_mcp_stdio.rs`）完成裁决。
- **已锁死前提（A / A / A，不可推翻）**：
  1. 一次落地纯文本 `.wikra/config.json` + MCP `fail-closed` + Rust 路径指针解耦 + 存量库整目录语义映射 UI 与可选原位元信息体检/补齐；**编译 Prompt 零变更、SQLite Schema 零新表（维持 v8）、零新增外部依赖**。
  2. 领域分桶存量目录（如 `outter-brain` 的 `70-knowledge/<领域>/`）AI 新页统一落入单一可配落点，不让 LLM 自动猜领域子目录。
  3. 批量物理搬迁目录 / 重写全库双链与附件明确列为 **Non-Goal**（交还 Obsidian 原生改链）。

---

## 一、11 项核心设计逐条比对与裁决表

每条决策均明确标注**采纳了谁的**以及**另一边为什么没采纳**。

### 1. `.wikra/config.json` Schema 风格与字段克制度
- **Track A**：13 字段，支持缺省推导与 `#[serde(default)]`；包含 `skill_path`，不含 `raw_origins`。
- **Track B**：14 字段，采用严格 JSON Schema（14 键全必填 + `additionalProperties: false`）；固定根 `SKILL.md`（不设 `skill_path`），增加 `raw_origins: { dirs, files }`。
- **裁决（融合：Track A 宽容手写解析 + Track B 固定根 `SKILL.md`）**：
  - **采纳 Track B 固定根 `SKILL.md`**：取消 `skill_path`。原因：Claude Code / Codex / OpenViking 均按 Vault 根发现 `SKILL.md`，自定义路径属 YAGNI（**未采纳 Track A 的 `skill_path`**）。
  - **采纳 Track A 的缺省容错与可读性**：`version` 必须为 `1`，其余集合/可选字段使用 `#[serde(default)]`，未知键记录诊断提示而不整库拒载。原因：`.wikra/config.json` 允许用户手写，要求手写 14 个必填字段（含空数组）会造成糟糕体验（**未采纳 Track B 的全必填 + `additionalProperties: false`**）。
  - **`raw_origins` 留作待用户拍板 D2（总控推荐不加进 JSON，改在保存配置时校验拦截）**。

### 2. 旧状态目录兼容（`.flash-marking-down/`）与权威源迁移
- **Track A**：修正 `WorkspaceFiles::open_layout` 优先检查 `state.sqlite` 存在性（防止老库手建 `.wikra/config.json` 割裂旧 DB）；首次打开存量库**惰性零写盘**（不自动创建 `config.json`）；保存配置时原子写 `config.json` 并单向镜像旧 SQLite 三键；存在合法 JSON 时 `Storage::open` 不再用 `settings.json.lastCaptureDir` 覆盖工作区 `capture_dir`。
- **Track B**：沿用现有 `open_layout`；首次桌面打开即迁移生成 `config.json` 并在 DB 写入 `vault_config_version=1`，退役旧三键不再双写镜像；存在迁移标记但 JSON 消失则报错不复活旧授权。
- **裁决（融合：Track A 惰性零侵入与 `open_layout` 修正 + Track B 退役 SQLite 旧三键双写与迁移标记）**：
  - **采纳 Track A 的 `open_layout` 修正与惰性零写盘**：打开存量库（如 `outter-brain`）Day-1 不自动新建 `config.json`，严守零侵入；且若老库已有 `.flash-marking-down/state.sqlite`，不会因用户手建 `.wikra/config.json` 丢失数据库（**未采纳 Track B 首次打开即自动落盘**）。
  - **采纳 Track B 退役 SQLite 旧三键双写镜像 + `vault_config_migrated = 1` 标记**：一旦写出 `config.json`，彻底以 JSON 为唯一真相源，不再维护 SQLite `raw_dir`/`capture_dir`/`mcp_raw_allow` 双写同步，杜绝双源打架（**未采纳 Track A 的单向镜像写回**）；同时 `vault_config_migrated = 1` 可防止 JSON 被意外删除后回退旧授权或绕过 `exclude_dirs`。
  - **共同采纳**：修复 `storage.rs:294` + `capture_commands.rs:161` 用应用级 `settings.json.lastCaptureDir` 跨库覆盖工作区 `capture_dir` 的隐患。

### 3. 四分区（`Exclude / Raw / Wiki / Human`）嵌套优先级裁决
- **Track A**：`Exclude` 最高 → 其余在 `Raw / Human / Wiki` 间按最长前缀匹配（LPM），同路径冲突按 `Raw > Human > Wiki` → 兜底 `Human`。
- **Track B**：`Exclude` 最高 → 其次所有 `Raw`（含 `capture_dir`/`clips_dir`）→ 其余在 `Wiki / Human` 间按最长前缀匹配（LPM）→ 兜底 `Human`。
- **裁决（采纳 Track B）**：
  - **采纳 `Exclude > Raw > LPM(Wiki, Human) > Human`**：原因很决定性——`Raw` 是不可变原件区，其子目录**绝不应**被反向开洞设为可写 `Wiki`；而 `Human` 目录（如 `50-work`）下的子目录既可设为 `Raw`（如 `50-work/work-weekly`），`20-projects` 下的纯净子目录也可单独设为 `Wiki`，`70-knowledge` 下的草稿子目录也可单独降回 `Human`。**未采纳 Track A 对 `Raw` 与 `Wiki` 平级 LPM**，避免在不可变原料区里意外挖出 AI 写洞。
  - 两者共识：保存配置时严禁同一规范路径声明互斥角色，并拒绝 `capture_dir`/`clips_dir` 落入 `Exclude`/`Wiki`，拒绝 `new_page_dir`/`type_dirs[*]` 落出有效 `Wiki`。

### 4. MCP `fail-closed` 策略（DB 正常 vs `files_only` 降级 vs 无配置文件）
- **Track A**：`config.json` 存在且合法时 DB 与 `files_only` 共享配置；`config.json` 损坏时全拒；无 `config.json` 且降级时强制 `mcp_raw_allow = []` 且仅白名单放行存在的 `wiki/`（无 `wiki/` 的存量库自动 0 暴露）。
- **Track B**：任何时候只要无有效 `config.json`，MCP 一律仅保留握手与工具发现、拒绝读取一切内容（连 `wiki/` 也不放行），防止曾设 `exclude_dirs` 的库因配置丢失泄密。
- **裁决（融合方案，列为待拍板 D1，总控推荐融合态 A）**：
  - `config.json` **损坏**，或 DB 存在 `vault_config_migrated = 1` 标记但 `config.json` **丢失**：**一律全拒**（彻底吸收 Track B 的防删配置绕过护栏）。
  - 从未配置过的纯标准库（既无 `config.json` 又无迁移标记）：默认允许白名单放行存在的 `wiki/` 且 `mcp_raw_allow = []`（`outter-brain` 无 `wiki/` 依然 0 暴露，同时保住新库零门槛使用与 v7 降级兼容）。
  - 若用户追求极致严格（无 `config.json` 一律 0 暴露），可在 D1 中选择 B。

### 5. MCP `get_evidence` 对未授权 `raw/` 是否读盘核验 `verified`
- **Track A**：沿用 P0 已拍板的 **D3-A** 契约——Wiki 页引用未授权 `Raw` 时，返回页内 `quote` + 布尔 `verified` + `reason: "raw 未授权"`（绝不返上下段）；但若引用目标命中 **`Exclude`**，绝不读盘，直接返回 `verified: false` + 不可访问/原文缺失。
- **Track B**：只要 `Raw` 未授权，连原件也不打开，固定返回 `verified: false`（防范布尔盲注侧信道），为此改写现有 `wikra_mcp_stdio.rs:223` 断言。
- **裁决（采纳 Track A，并吸收 Track B 在 `documents.rs:441` 读盘前拦截 `Exclude`）**：
  - **未采纳 Track B 推翻 P0 D3-A**：P0 已由用户正式拍板“默认返回短引与 `verified` 证明非幻觉”，Wikra 是单人本机桌面工具，防范敌对攻击者针对本地 `raw/` 做布尔侧信道盲注违背 `AGENTS.md` 反过度防御红线。
  - **吸收 Track B 的真实源码发现**：`documents.rs:441` 当前先 `fs::read_to_string` 再调 `allows()`，若引用指向 `Exclude` 会触盘；P0.5 必须把 `is_excluded` 检查前置到 `fs::read_to_string` 之前，命中 `Exclude` 零触盘直接返回 `verified: false`。

### 6. 常驻 `wikra-mcp.exe` 的配置热感知与缓存策略
- **Track A**：保留跨请求 `Server.cache`，缓存键增加 `config_bytes: Option<Vec<u8>>` + `config: VaultConfig`，配置或文件变动立即失效重建。
- **Track B**：直接删除跨请求 `Catalog` 缓存，每次请求现场重扫重建（指出当前 `(len, max_mtime, sum_size)` 签名漏检等长修改/改名）。
- **裁决（采纳 Track A 轻缓存 + 吸收 Track B 补强签名精确度）**：
  - 每次 `tools/call` / `resources/read` 必实时只读 `config.json` 原始字节（< 4 KB，微秒级）并检查 `Corrupt`/迁移标记；缓存键升级为 **`(排序后的 (path, mtime_ns, file_size) 列表, config_bytes, db_available)`**（零内容哈希，彻底消灭 Track B 指出的等长改名漏检！）。
  - **未采纳 Track B 彻底删除缓存**：5,000 篇大库若每次 MCP 查询都全盘重读并 `Markdown::parse` 所有文件会退化到秒级延迟；精确元数据签名 + `config_bytes` 既保证下一请求毫秒级感知撤权/新增排除，又守住大库性能。

### 7. Rust 全链路解耦覆盖面（含 4 处隐蔽后台/旧入口）
- **Track A**：覆盖了 `vault_config.rs`、`workspace.rs`、`storage.rs`、`search.rs`、`documents.rs`、`route.rs`、`edit_ops.rs`、`apply.rs`、`recall.rs`、`lint.rs`、`agent.rs`、`inbox.rs`、`mcp.rs`、`capture_commands.rs`、`wikra_commands.rs`、`desktop_commands.rs` 等 16 处主链路。
- **Track B**：额外发现了 6 处易遗漏的隐蔽通道与并发细节：
  1. `storage/wiki.rs`（旧 Wiki 建页/目标/建议入口）
  2. `storage/m2_answer.rs`（直接 SQL 问答召回，防排除目录或冲突摘要外泄）
  3. `organize/buffer.rs` + `wikra_commands/buffer_worker.rs`（后台 60s 队列在模型发送前与落盘前均复核最新配置权限）
  4. `m2_commands.rs`（OpenViking 记忆同步与流式对话屏蔽 `Exclude`/`Human`）
  5. `search.rs` 并发扫描发布前核对配置版本（防旧扫描把新排除的目录写回 `search_documents`）
  6. `apply.rs` 自定义 `log_path` 采用原子替换；前端 `WorkbenchShell.vue:898` 重名双链跳转修复与 `src/utils/wikra.ts:227` 去除写死的 `wiki/concepts`。
- **裁决（全盘采纳 Track B 补遗 + Track A 主链路清单）**：确保四分区权限边界全仓无泄漏口。

### 8. `meta_path` 精确路径与 `created_at` 日期语义修正
- **两轨一致采纳**：
  - `meta_path` 改为完整相对路径精确匹配（`schema_path`、`index_path`、`log_path`、根 `SKILL.md`，四者互不占位，`index_path`/`log_path` 须落入有效 `Wiki`）；彻底不再误杀 `70-knowledge/<领域>/index.md` 或 `wiki/SKILL.md`。
  - 移除 `documents.rs:241-249` 的 `created_filetime` 回退及 `MarkdownEntry.created_filetime`；顺序为 Frontmatter `created`（兼容读旧 `createdAt`）→ 文件名 `YYYY-MM-DD` 合法公历日期前缀（校验真实月天数与闰年，拒绝 `2026-02-30`）→ `None`。
  - L1 只有 `orphan` 使用 24h 宽限（`None` 不获宽限）；前端手建知识页模板补 `created: YYYY-MM-DD`。
- **细微差异裁决（采纳 Track B）**：剪藏 `saved_at` 与快记 `captured_at` 保持各自事件时间语义，不与文档内容创作时间 `created_at` 混淆（原文列表按需独立投影收藏时间），为 P1 时序演进奠定干净语义（**未采纳 Track A 将 `clip.saved_at` 混入 `Document.created_at`**）。

### 9. 存量库「目录角色映射」扫描流程与隐私护栏
- **Track A**：进入弹窗直接 `scan_vault_layout` 扫顶层/二级目录给 4 类推荐与 4 类风险警告（混放、重名 stem、领域分桶、子目录 Schema）。
- **Track B**：`scan_vault_mapping(session, draftExcludes, inspectDirs)` —— 允许先勾选私密排除目录再点「扫描建议」，排除目录在枚举前即剪枝；保存前展示直观生效摘要（哪些目录参与整理/新页落点/MCP 可见范围），并带 `expectedConfigRevision` 防并发覆盖。
- **裁决（采纳 Track B 隐私前置流程 + Track A 的 4 类启发式风险规则与左栏同树展现）**：
  - 扫描支持传入 `draftExcludes` 先剪枝再分析，杜绝在隐私目录读取任何文件头；保存带版本号乐观锁并展示生效预览。
  - 前端收纳在 `SettingsModal.vue` 的目录映射弹窗，左栏 `Human` 区沿用同树展示 + 低调 `人工` 徽标（采纳 Track A，不新增第三导航层级，保持 Rev.3 简洁度）。

### 10. 「原位元信息体检 / 补齐」的字段边界与 YAML 保真
- **两轨一致采纳**：
  - 仅扫描 `Zone::Wiki && !is_meta`，跳过 `blocked()` 与 `wikra-managed: false`；`created` 仅从合法文件名 `YYYY-MM-DD` 前缀提取，无则留空不造假日期；通过常规 `Changeset`（`trigger = "原位元信息补齐"`）落盘与按页撤销（零新表）。
- **关键差异裁决**：
  - **YAML 边界保护（采纳 Track B）**：在 `markdown.rs` 新增行尾插入函数（保真 BOM/CRLF/注释/缩进/插件字段），遇到引号键、合并键、重复键或无法 100% 确认键是否存在的复杂 Frontmatter 时**直接跳过整页不硬插**。
  - **提交安全（采纳 Track B）**：前端仅提交 `configRevision + [(path, expectedHash, selectedFields)]`，字段值由后端重新校验推导；遇外部并发改动整批零写入并指出需刷新页。
  - **`type` 无唯一目录映射时的默认值策略（列为待拍板 D3，总控推荐 Track B 克制方案）**：见下方待决项 D3。

### 11. 既有自动化测试影响范围
- **Track A** 找出 3 处；**Track B** 额外查出第 4 处（均已源码核实）：
  1. `src-tauri/tests/wikra_mcp_stdio.rs:190-241`（`notes-obsidian/Arch.md` 改为未绑定拒读、配置进 `wiki_roots` 后可读）
  2. `src-tauri/src/storage/wikra/p0_tests.rs:774`（`wiki/SKILL.md` 不再被误杀为元文件，改用根 `SKILL.md` 并增测子目录同名普通页）
  3. `src-tauri/src/storage/wikra/p0_tests.rs:652-708`（`Operations.md` 补近期 `created` 保留 24h 宽限测试，另补无日期报 `orphan` 正例）
  4. `src-tauri/src/storage/wikra/tests.rs:107-202`（`Topics/summary.md` 拆成未绑定为 `human` 本地可读可搜 + 绑定 `Topics` 进 `wiki_roots` 后为 `wiki`）

---

## 二、统一方案架构摘要（推荐配置）

### 1. `.wikra/config.json` 最终推荐结构（`version = 1`）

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

- **新库初始化（`init_standard_vault`）**：原子写出上述标准默认 `.wikra/config.json`。
- **存量库零配置打开（旁挂态）**：不自动写文件；若无 `wiki/` 目录则 `wiki_roots = []`，全部既有目录默认归 `Human` 只读，MCP `fail-closed` 零暴露。
- **`outter-brain` 原位绑定示例**：
  - `wiki_roots: ["30-decisions", "70-knowledge"]`
  - `raw_dirs: ["00-inbox", "90-raw", "50-work/work-weekly"]`、`capture_dir: "00-inbox"`、`clips_dir: "00-inbox/clips"`
  - `human_dirs: ["10-people", "20-projects", "60-logs"]`
  - `exclude_dirs: [".git", ".obsidian", ".trash", "output", "<隐私子目录>"]`
  - `new_page_dir: "70-knowledge/_wikra"`、`type_dirs: { "decision": "30-decisions" }`
  - `schema_path: "70-knowledge/SCHEMA.md"`、`index_path: "70-knowledge/_wikra/index.md"`（或 `null`）、`log_path: "70-knowledge/_wikra/log.md"`（或 `null`）

### 2. 新增 IPC（5 个）与 UI 最小范围
- `get_vault_config(session)`
- `scan_vault_mapping(session, draftExcludes, inspectDirs)`
- `save_vault_config(session, expectedRevision, config)`
- `preview_vault_metadata(session, scope?)`
- `apply_vault_metadata(session, configRevision, selections)`
- **UI 落点**：仅在 `SettingsModal.vue` 新增「目录角色映射」弹窗（`VaultMappingModal.vue`）与 `OrganizeView.vue` 新增「原位元信息体检与补齐」弹窗（`MetadataBackfillModal.vue`），外加 `LibrarySidebar` 多根显示 / `Human` 轻标识与打开未配置存量库时的非阻塞引导条。

---

## 三、待您拍板的 3 个关键实现取舍（D1–D3）

| 编号 | 取舍议题 | 选项 A（总控推荐） | 选项 B |
|---|---|---|---|
| **D1** | **无 `config.json` 时 `wikra-mcp.exe` 的降级水位** | **融合方案**：`config.json` 损坏或曾迁移后缺失（DB 有 `vault_config_migrated=1`）时**一律全拒**；从未配置过的纯标准库仅白名单放行存在的 `wiki/` 且 `mcp_raw_allow = []`（`outter-brain` 等无 `wiki/` 库依然 0 暴露） | **极致严格（Track B）**：只要没有合法 `config.json`，MCP 一律只留握手与工具发现、拒绝读取一切目录（哪怕目录叫 `wiki/`） |
| **D2** | **历史已登记原件是否写进 `config.json`（`raw_origins`）** | **克制方案**：不往 `config.json` 增加 `raw_origins` 清单（保持配置纯净可读）；在桌面端保存配置时校验 DB 中已登记的旧原件路径，若被新 `wiki_roots` 包含则直接拦截提醒保留在 `raw_dirs` | **便携防御（Track B）**：在 `config.json` 中维护 `raw_origins: { dirs, files }`，确保即便删除 SQLite DB 后旧原件落入新 `wiki_roots` 也不会变成可见 Wiki |
| **D3** | **无唯一类型目录（如 `70-knowledge/<领域>/`）的 `type` 原位补齐** | **克制不猜（Track B）**：仅对有唯一 `type_dirs` 映射的目录（如 `30-decisions/ → decision`）自动建议补 `type`；`70-knowledge/` 仅报告缺 `type`、不默认批量塞 `concept`（防止制造假元数据） | **提供默认类型批量补（Track A）**：允许用户在体检弹窗选择默认类型（默认 `concept`），对 `70-knowledge/` 下缺 `type` 的页面一键批量补齐 |
