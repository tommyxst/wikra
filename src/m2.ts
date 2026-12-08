export type WorkspacePage = 'records' | 'organize' | 'wiki' | 'tasks' | 'answers'
export type LeftTab = 'notes' | 'wiki' | 'tasks'
export type DrawerTab = 'conflicts' | 'wiki'

export type WikiDocument = {
  path: string
  title: string
  preview: string
  folder: string
  mapped: boolean
  pendingSuggestions: number
  conflictSuggestions: number
  updatedAt: string | null
}

export type DraftDto = {
  revision: number
  body: string | null
}

export type RecoveryErrorDto = {
  requestId: string
  message: string
}

export type OpenedWorkspace = {
  session: string
  root: string
  captureDir: string
  rawDir: string
  draft: DraftDto
  recovered: string[]
  recoveryErrors: RecoveryErrorDto[]
  pendingRequestId: string | null
  configStatus: VaultConfigStatus
  configPath: string
  configError: string | null
  wikiRoots: string[]
  rawDirs: string[]
  newPageDir: string | null
}

export type RecentCapture = {
  path: string
  blockId: string | null
  capturedAt: string
  body: string
  contentHash: string
  isCapture: boolean
}

export type SearchHit = {
  path: string
  capturedAt: string | null
  contentHash: string
  preview: string
  titleText: string
  isCapture: boolean
}

export type SearchPage = {
  hits: SearchHit[]
  hasMore: boolean
  skipped: number
}

export type IndexRebuildResult = {
  indexed: number
  skipped: number
}

export type RecordSource = {
  state: 'current' | 'changed'
  contentHash: string
  body: string
  isCapture: boolean
}

export type HotkeyChoice = {
  id: string
  label: string
}

export type HotkeyStatus = {
  id: string
  active: boolean
  error: string | null
  choices: HotkeyChoice[]
}

export type CredentialSlot = 'model' | 'memory'
export type CredentialState = 'unlinked' | 'linked' | 'missing' | 'unavailable' | 'invalid'
export type CredentialReference = {
  slot: CredentialSlot
  target: string
  state: CredentialState
}

export type ModelConfig = {
  endpoint: string
  model: string
  enabled: boolean
  ready: boolean
  requiresCredential: boolean
}

export type MemoryConfig = {
  baseUrl: string
  namespace: string
  enabled: boolean
  syncResources: boolean
  commitMemories: boolean
}

export type IntegrationsConfig = {
  model: ModelConfig | null
  memory: MemoryConfig | null
  credentials: CredentialReference[]
}

export type MemorySyncStatus = 'pending' | 'synced' | 'failed'

export type RecordEntry = {
  id?: string
  path: string
  locator?: string
  capturedAt: string | null
  text: string
  contentHash: string
  titleText: string
  isCapture: boolean
  organizeStatus?: string
  openConflictCount?: number
}

export function recordTitle(record: Pick<RecordEntry, 'titleText'>): string {
  return record.titleText.trimStart().split('\n', 1)[0]?.replace(/^#{1,6}\s+/, '').trim() || '未命名记录'
}

export type SourceView =
  | { state: 'opening' }
  | { state: 'opened'; changed: boolean; contentHash: string; body: string; isCapture: boolean }
  | { state: 'failed'; error: import('./api/errors').UiError }

export type IndexFeedback =
  | { state: 'building' }
  | { state: 'ready'; indexed: number; skipped: number }
  | { state: 'failed'; error: import('./api/errors').UiError }

export type OrganizedTask = {
  id: string
  text: string
  assignee: string | null
  due: string | null
  done: boolean
  line: number | null
}

export type OrganizeResult = {
  summary: string
  decisions: string[]
  tasks: OrganizedTask[]
  sourceChanged: boolean
  lastError: string | null
}

export type NoteSummary = {
  id: string
  path: string
  locator: string
  blockId: string | null
  capturedAt: string
  title: string
  bodyPreview: string
  contentHash: string
  isCapture: boolean
  organizeStatus: 'idle' | 'queued' | 'running' | 'done' | 'failed' | string
  ovResourceStatus: MemorySyncStatus
  ovMemoryStatus: MemorySyncStatus
  openConflictCount: number
}

export type ConflictStatus = 'open' | 'keep_current' | 'accept_incoming' | 'keep_both'

export type ConflictItem = {
  id: string
  topic: string
  currentLabel: string
  currentPath: string | null
  currentText: string
  incomingLabel: string
  incomingPath: string | null
  incomingText: string
  status: ConflictStatus
  resolutionNote: string | null
  createdAt: string
  resolvedAt: string | null
}

export type WikiSuggestionStatus = 'pending' | 'applied' | 'rejected' | 'conflict' | 'reverted'

export type WikiSuggestion = {
  id: string
  noteId: string | null
  targetPath: string
  baseHash: string
  beforeText: string
  afterText: string
  reason: string
  status: WikiSuggestionStatus
  createdAt: string
}

export type NoteDetail = {
  id: string
  path: string
  locator: string
  blockId: string | null
  capturedAt: string | null
  title: string
  body: string
  contentHash: string
  isCapture: boolean
  organizeStatus: string
  organize: OrganizeResult | null
  organizeError: string | null
  ovResourceStatus: MemorySyncStatus
  ovResourceUri: string | null
  ovMemoryStatus: MemorySyncStatus
  ovError: string | null
  conflicts: ConflictItem[]
  wikiSuggestions: WikiSuggestion[]
}

export type DrawerCounts = {
  openConflicts: number
  pendingWiki: number
}

export type DocumentKind = 'wiki' | 'tasks'
export type DocumentMapping = {
  kind: DocumentKind
  path: string
}

export type TaskState = 'open' | 'done' | 'cancelled' | 'invalid'
export type TaskEntry = {
  id: string
  path: string
  expectedLine: string
  text: string
  state: TaskState
  sourcePath: string
  sourceIsCapture: boolean
  manual: boolean
  assignee: string | null
  due: string | null
  noteId: string | null
}

export type TaskList = {
  path: string
  revision: string
  entries: TaskEntry[]
  repairMessages: string[]
}

export type CitationKind = 'local' | 'ov_memory' | 'ov_resource'

export const citationKindLabels: Record<CitationKind, string> = {
  local: '[本地]',
  ov_memory: '[OpenViking 记忆]',
  ov_resource: '[OpenViking 原文]',
}

export type CitationItem = {
  index: number
  kind: CitationKind
  path: string
  title: string
  snippet: string
  capturedAt: string | null
}

export type MemoryItem = {
  uri: string
  kind: Exclude<CitationKind, 'local'>
  title: string
  content: string
}

export type MemorySource = Omit<MemoryItem, 'content'>

export type MemoryPreview = MemorySource & (
  | { state: 'opening' }
  | { state: 'opened'; content: string }
  | { state: 'failed'; error: import('./api/errors').UiError }
)

export type ConversationSummary = {
  id: string
  title: string
  createdAt: string
  updatedAt: string
}

export type ChatMessage = {
  id: string
  conversationId: string
  role: 'user' | 'assistant' | string
  content: string
  citations: CitationItem[]
  relatedConflicts: ConflictItem[]
  createdAt: string
  notice?: string | null
}

export type ConversationDetail = {
  conversation: ConversationSummary
  messages: ChatMessage[]
}

export type ChatTurn = {
  conversation: ConversationSummary
  userMessage: ChatMessage
  assistantMessage: ChatMessage
}

export const conflictStatusLabels: Record<ConflictStatus, string> = {
  open: '待确认',
  keep_current: '保留现有说法',
  accept_incoming: '改用新说法',
  keep_both: '两种说法都保留',
}

export const conflictStatusTone: Record<ConflictStatus, string> = {
  open: 'badge-warn',
  keep_current: 'badge-accent',
  accept_incoming: 'badge-success',
  keep_both: 'badge-accent',
}

export const wikiStatusLabels: Record<WikiSuggestionStatus, string> = {
  pending: '待审阅',
  applied: '已采纳',
  rejected: '已拒绝',
  conflict: '版本冲突',
  reverted: '已撤销',
}

export const wikiStatusTone: Record<WikiSuggestionStatus, string> = {
  pending: 'badge-warn',
  applied: 'badge-success',
  rejected: 'badge-muted',
  conflict: 'badge-error',
  reverted: 'badge-accent',
}

const GENERATED_CAPTURE_FILE = /^(?:[0-9a-f]{32}\.md|[^\\/]+\.md#fmd-note:[0-9a-f]{8,16})$/i

export function isGeneratedCaptureFile(path: string): boolean {
  const base = path.split(/[\\/]/).pop() ?? ''
  return GENERATED_CAPTURE_FILE.test(base)
}

export function presentSourceMarkdown(text: string): string {
  return text.replace(/[ \t]+<!-- fmd-note:[0-9a-f]{8,16} -->$/gim, '').replace(
    /(^| · )来源：([^\r\n]+?)（第 (\d+–\d+ 行)） <!-- fmd-source:[0-9a-f]{32} fmd-revision:[0-9a-f]{64} -->/gm,
    (citation, prefix: string, path: string, lines: string) =>
      isGeneratedCaptureFile(path) ? `${prefix}来源：随手记（第 ${lines}）` : citation,
  )
}

export function useSourcePresentation() {
  return {
    showSourcePath: (path: string | undefined, isCapture?: boolean) =>
      Boolean(path && !(isCapture ?? isGeneratedCaptureFile(path))),
    sourceMarkdown: (text: string) => presentSourceMarkdown(text),
  }
}

// ============================================================================
// Wikra v2.0 Frozen DTO Contracts (§2–§3)
// ============================================================================

export type ThemeName = 'slate' | 'paper'
export type DocWidthMode = 'readable' | 'full'
export type CaptureCommitMode = 'only' | 'queue' | 'now'

export interface LibraryDocSummary {
  path: string
  title: string
  folder: string
  docType: 'decision' | 'concept' | 'synthesis' | 'entity' | 'note' | string
  typeLabel: string
  aliases: string[]
  tags: string[]
  updatedAt: string | null
  citationCount: number
  pendingConflictCount: number
  wikraCore: boolean
  status?: string | null
  zone: 'wiki' | 'human'
}

export interface RawFileSummary {
  id: string
  path: string
  title: string
  kind: 'note' | 'clip'
  kindLabel: '随手笔记' | '收藏原文' | string
  createdAt: string | null
  sourceUrl: string | null
  linkedPagePaths: string[]
}

export interface LibraryTree {
  rawDir: string
  wikiRoots: string[]
  rawDirs: string[]
  humanDirs: string[]
  wikiPages: LibraryDocSummary[]
  rawFiles: RawFileSummary[]
}

export interface DocCitation {
  id: string
  refLabel: string
  rawPath: string
  label: string
  quote: string
}

export interface DocBacklink {
  pagePath: string
  title: string
  excerpt: string
}

export interface DocTaskItem {
  id: string
  lineNumber: number
  expectedLine: string
  text: string
  done: boolean
}

export interface DocumentDetail {
  kind: 'wiki' | 'raw'
  zone: 'wiki' | 'human' | 'raw'
  path: string
  title: string
  body: string
  contentHash: string
  updatedAt: string | null
  docType: string
  typeLabel: string
  aliases: string[]
  tags: string[]
  wikraCore: boolean
  status?: string | null
  supersedes?: string[]
  sourceUrl: string | null
  pendingConflictIds: string[]
  outline: string[]
  tasks: DocTaskItem[]
  citations: DocCitation[]
  backlinks: DocBacklink[]
  linkedWikiPaths: string[]
  hasProtectedSection: boolean
}

export interface InboxParagraph {
  id: string
  heading: string
  text: string
  highlighted: boolean
  compiled: boolean
}

export interface InboxItemSummary {
  id: string
  title: string
  domain: string
  sourceType: string
  url: string | null
  rawPath: string
  savedAt: string
  readTime: string
  fetchStatus: 'full' | 'stub'
  state: 'unread' | 'reading' | 'compiled' | 'archived'
  wordCount: number
  highlightCount: number
}

export interface CompileSummary {
  changesetId: string
  applied: number
  pending: number
  dropped: number
  remainingParagraphs: number
  noop: boolean
  summary: string
  sourcePaths: string[]
}

export interface InboxItemDetail extends InboxItemSummary {
  summaryPoints: string[]
  relatedPagePaths: string[]
  paragraphs: InboxParagraph[]
  compileSummary?: CompileSummary | null
}

export type ChangesetPageState = 'applied' | 'reverted' | 'kept_modified'

export interface ChangesetPage {
  path: string
  title: string
  state: ChangesetPageState | string
}

export type ChangesetOpOutcome = 'applied' | 'pending_review' | 'discarded' | 'dropped' | 'reverted'

export interface ChangesetOp {
  seq: number
  op: 'create_page' | 'append_section' | 'replace_section' | 'add_link' | 'set_frontmatter_key' | string
  label: string
  targetPath: string
  targetTitle: string
  outcome: ChangesetOpOutcome | string
  reason: string
  conflictId: string | null
  childChangesetId: string | null
}

export interface ChangesetItem {
  id: string
  time: string
  trigger: string
  modelAlias: string
  status: 'applied' | 'partial' | 'reverted' | 'partially_reverted' | 'noop' | string
  summary: string
  note: string
  parentId: string | null
  droppedClaims: number
  sourcePath?: string | null
  pagePaths: string[]
  pages: ChangesetPage[]
  ops: ChangesetOp[]
}

export interface ChangesetPageDiff {
  path: string
  title: string
  state: ChangesetPageState | string
  hasPending: boolean
  pendingReasons: string[]
  hasProtectedSection: boolean
  before: string | null
  after: string | null
  current: string | null
  externallyModified: boolean
}

export interface ChangesetDetail {
  changeset: ChangesetItem
  pages: ChangesetPageDiff[]
}

export interface RevertChangesetResult {
  changeset: ChangesetItem
  restored: string[]
  keptModified: string[]
}

export type SemanticLintScope =
  | { kind: 'page'; path: string }
  | { kind: 'recent'; days: number }
  | { kind: 'folder'; path: string }

export interface LintFindingFix {
  kind: 'safe' | 'one_click'
  label: string
}

export interface LintFindingEvidence {
  quoteA: string
  quoteB: string
  pathA: string
  pathB: string
  titleA: string
  titleB: string
}

export interface LintFinding {
  id: string
  layer: 'L1' | 'L2'
  rule: string
  severity: 'error' | 'warn' | 'info'
  pagePath: string
  pageTitle: string
  line: number | null
  relatedPaths: string[]
  message: string
  dismissed: boolean
  fix: LintFindingFix | null
  evidence: LintFindingEvidence | null
}

export interface LintReport {
  generatedAt: string
  pageCount: number
  unreadable: number
  durationMs: number
  findings: LintFinding[]
}

export interface LintFixResult {
  changeset: ChangesetItem | null
  indexRebuilt: boolean
  report: LintReport
}

export interface SemanticLintPreview {
  pages: string[]
  pageCount: number
  pairCount: number
  estimatedChars: number
  modelAlias: string
}

export interface WikilinkCandidate {
  path: string
  stem: string
  title: string
  aliases: string[]
  folder: string
  typeLabel: string
  linkText: string
  ambiguousStem: boolean
}

export interface WikilinkMatch {
  path: string
  title: string
  typeLabel: string
  updatedAt: string | null
}

export interface WikilinkResolution {
  status: 'unique' | 'ambiguous' | 'missing'
  matches: WikilinkMatch[]
}

export interface CitationContext {
  rawPath: string
  quote: string
  verified: boolean
  paragraph: string | null
  prev: string | null
  next: string | null
  reason: string | null
}

export interface RawDirOption {
  path: string
  fileCount: number
  isCaptureDir: boolean
}

export interface AgentIntegrationSnippets {
  claudeCli: string
  mcpJson: string
  codexToml: string
}

export interface AgentIntegration {
  mcpExePath: string
  mcpExeExists: boolean
  vaultRoot: string
  rawDir: string
  rawDirs: RawDirOption[]
  rawAllow: string[]
  snippets: AgentIntegrationSnippets
  skillPath: string
  skillExists: boolean
  configStatus: VaultConfigStatus
  wikiRoots: string[]
  rawRoots: string[]
  excludeDirs: string[]
  schemaPath: string | null
  indexPath: string | null
}

export interface ExportSkillResult {
  path: string
  action: 'created' | 'updated' | 'unchanged'
}

export interface McpTestResult {
  ok: boolean
  protocolVersion: string | null
  tools: string[]
  error: string | null
}

export interface BufferQueueItem {
  id: string
  noteId: string
  path: string
  title: string
  preview: string
  queuedAt: string
}

export interface OrganizeSuggestion {
  id: string
  kind: 'review' | 'orphan' | string
  kindLabel: string
  title: string
  detail: string
  actionLabel: string
  pagePath: string
}

export interface OrganizeOverview {
  conflicts: ConflictItem[]
  changesets: ChangesetItem[]
  suggestions: OrganizeSuggestion[]
  bufferQueue: BufferQueueItem[]
  bufferSecondsLeft: number
  bufferOrganizing: boolean
  bufferError: string | null
}

export interface CaptureCommitResult {
  path: string
  noteId: string
  queued: boolean
  bufferSecondsLeft: number
}

export interface TeachbackTurn {
  step: number
  totalSteps: number
  prompt: string
  feedback: string
  suggestedInsight: string | null
}

export interface GlobalSearchHit {
  kind: 'wiki' | 'raw' | 'citation'
  kindLabel: '知识页' | '随手笔记' | '收藏原文' | '原文引文' | string
  title: string
  subtitle: string
  targetPath: string
  citationId: string | null
}

// ============================================================================
// Wikra P0.5 Frozen Vault Config & Metadata Backfill Contracts (§3.2)
// ============================================================================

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

export interface MetadataBackfillSelection {
  path: string
  expectedHash: string
  fields: Array<'type' | 'created'>
}

export interface MetadataBackfillApplyResult {
  changeset: ChangesetItem | null
  updatedCount: number
}

// ============================================================================
// Wikra Overview Home Contracts
// ============================================================================

export interface OverviewRawSource {
  path: string
  name: string
  kind: 'note' | 'clip'
  kindLabel: string
}

export interface OverviewLinkedPage {
  path: string
  title: string
  shortTitle: string
}

export interface OverviewQuote {
  text: string
  sourceLabel: string
  rawPath: string | null
  verified: boolean
}

export interface OverviewCard {
  path: string
  code: string
  docType: string
  typeLabel: string
  zone: 'wiki' | 'human'
  folder: string
  title: string
  summary: string
  updatedAt: string | null
  citationCount: number
  hasConflict: boolean
  pendingConflictIds: string[]
  rawSources: OverviewRawSource[]
  links: OverviewLinkedPage[]
  quote: OverviewQuote | null
}

export interface OverviewHeatmapDay {
  date: string
  weekday: number
  isToday: boolean
  isFuture: boolean
  compiles: number
  citations: number
  dropped: number
  level: 0 | 1 | 2 | 3 | 4
}

export interface OverviewMcpStatus {
  ready: boolean
  wikiFolderCount: number
  rawAllowCount: number
  mcpJsonSnippet: string
}

export interface WikraOverview {
  wikiPageCount: number
  rawFileCount: number
  openConflictCount: number
  pendingInboxCount: number
  cards: OverviewCard[]
  heatmap: OverviewHeatmapDay[]
  totalCompiles18w: number
  mcp: OverviewMcpStatus
}

// ============================================================================
// Web Clipper Contracts (Loopback HTTP + wikra:// Wakeup)
// ============================================================================

export interface ClipperStatus {
  enabled: boolean
  listening: boolean
  port: number
  boundPort: number | null
  protocolRegistered: boolean
  protocolMatchesCurrentExe: boolean
  protocolTargetPath: string | null
  tokenLinked: boolean
  extensionDirPath: string
  extensionDirExists: boolean
  lastError: string | null
}

export interface PendingClipperPair {
  pairId: string
  code: string
  clientName: string
  expiresInSec: number
}

export interface PendingClipOpen {
  vaultRoot: string
  inboxId: string
  title: string
  rawPath: string
  duplicated: boolean
  stubCompleted: boolean
  previousClipDate: string | null
  silent: boolean
  focusDeferredReason: string | null
}
