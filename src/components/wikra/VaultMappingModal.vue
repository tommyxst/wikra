<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { api } from '../../api/client'
import { parseAppError, type UiError } from '../../api/errors'
import ErrorNotice from '../ErrorNotice.vue'
import UiIcon from '../../UiIcon.vue'
import type {
  RegisteredRawDir,
  VaultConfig,
  VaultConfigState,
  VaultDirCandidate,
  VaultLayoutRisk,
  VaultLayoutRiskKind,
  VaultMappingScan,
  VaultZone,
} from '../../m2'
import {
  DEFAULT_CONFIG_EXCLUDES,
  matchesVaultPrefix,
  normalizeVaultRelPath,
  resolveVaultZone,
  SYSTEM_EXCLUDE_DIRS,
  validateVaultRelPath,
  type VaultZoneRules,
} from '../../utils/wikra'

interface DirRow {
  path: string
  parentPath: string | null
  depth: number
  role: VaultZone | null
  scanned: boolean
  mdCount: number | null
  nonMdCount: number | null
  suggestedZone: VaultZone | null
  reason: string
  risks: VaultLayoutRisk[]
  suggestedTypeDir: 'concept' | 'entity' | 'decision' | 'synthesis' | null
  suggestedNewPageDir: string | null
}

type TypeDirKey = 'decision' | 'concept' | 'entity' | 'synthesis'

interface FormFields {
  captureDir: string
  clipsDir: string
  newPageDir: string
  typeDirs: Record<TypeDirKey, string>
  schemaPath: string
  indexPath: string
  logPath: string
}

const TYPE_DIR_ITEMS: ReadonlyArray<{ key: TypeDirKey; label: string; fieldTitle: string }> = [
  { key: 'decision', label: '决策', fieldTitle: '决策类知识页默认文件夹' },
  { key: 'concept', label: '概念', fieldTitle: '概念类知识页默认文件夹' },
  { key: 'entity', label: '实体', fieldTitle: '实体类知识页默认文件夹' },
  { key: 'synthesis', label: '综述', fieldTitle: '综述类知识页默认文件夹' },
]

const EXTRA_TYPE_ITEMS = TYPE_DIR_ITEMS.slice(1)

const ZONE_OPTIONS: ReadonlyArray<{ id: VaultZone; label: string }> = [
  { id: 'exclude', label: '忽略' },
  { id: 'raw', label: '原文' },
  { id: 'wiki', label: '知识页' },
  { id: 'human', label: '个人' },
]

const ZONE_LABELS: Record<VaultZone, string> = {
  exclude: '忽略',
  raw: '原文',
  wiki: '知识页',
  human: '个人',
}

const RISK_META: Record<VaultLayoutRiskKind, { label: string; tone: string }> = {
  mixed_directory: { label: '混放', tone: 'warning' },
  duplicate_stem: { label: '重名', tone: 'warning' },
  domain_bucket_subdirs: { label: '按主题分目录', tone: 'info' },
  nested_schema_found: { label: '发现规范文件', tone: 'success' },
}

const props = defineProps<{
  open: boolean
  desktop: boolean
  session: string
  vaultRoot: string
  vaultName: string
  stacked?: boolean
}>()

const emit = defineEmits<{
  close: []
  saved: [state: VaultConfigState]
  reloaded: [state: VaultConfigState]
  toast: [message: string]
}>()

const loading = ref(false)
const scanning = ref(false)
const saving = ref(false)
const pickingField = ref<string | null>(null)

const loadError = ref<UiError | null>(null)
const scanError = ref<UiError | null>(null)
const saveError = ref<UiError | null>(null)
const rawOriginError = ref<string | null>(null)
const versionConflict = ref(false)

const configState = ref<VaultConfigState | null>(null)
const lastScan = ref<VaultMappingScan | null>(null)
const rows = ref<DirRow[]>([])
const expanded = ref<Record<string, boolean>>({})
const extraTypesOpen = ref(false)
const preservedMcpRawAllow = ref<string[]>([])
const savedSnapshot = ref('')

const fields = ref<FormFields>({
  captureDir: '',
  clipsDir: '',
  newPageDir: '',
  typeDirs: { decision: '', concept: '', entity: '', synthesis: '' },
  schemaPath: '',
  indexPath: '',
  logPath: '',
})

const systemExcludeLower = new Set<string>(SYSTEM_EXCLUDE_DIRS.map((d) => d.toLowerCase()))

function findRowByPath(path: string): DirRow | undefined {
  const lower = normalizeVaultRelPath(path).toLowerCase()
  return rows.value.find((r) => normalizeVaultRelPath(r.path).toLowerCase() === lower)
}

function getParentRow(row: DirRow): DirRow | undefined {
  if (!row.parentPath) return undefined
  return findRowByPath(row.parentPath)
}

function hasChildren(path: string): boolean {
  const lower = normalizeVaultRelPath(path).toLowerCase()
  return rows.value.some((r) => r.parentPath && normalizeVaultRelPath(r.parentPath).toLowerCase() === lower)
}

function effectiveRoleOf(row: DirRow, visited = new Set<string>()): VaultZone {
  const key = row.path.toLowerCase()
  if (visited.has(key)) return row.role ?? 'human'
  visited.add(key)
  const parent = getParentRow(row)
  const parentEff = parent ? effectiveRoleOf(parent, visited) : null
  if (parentEff === 'exclude') return 'exclude'
  if (parentEff === 'raw') {
    return row.role === 'exclude' ? 'exclude' : 'raw'
  }
  return row.role ?? parentEff ?? 'human'
}

function sortRowsTreeOrder(input: DirRow[]): DirRow[] {
  const byParent = new Map<string, DirRow[]>()
  for (const r of input) {
    const pKey = r.parentPath ? normalizeVaultRelPath(r.parentPath).toLowerCase() : ''
    const list = byParent.get(pKey) || []
    list.push(r)
    byParent.set(pKey, list)
  }
  const out: DirRow[] = []
  const visited = new Set<string>()
  const walk = (parentKey: string) => {
    const list = byParent.get(parentKey) || []
    list.sort((a, b) => a.path.localeCompare(b.path, 'zh-CN', { numeric: true, sensitivity: 'base' }))
    for (const item of list) {
      const k = normalizeVaultRelPath(item.path).toLowerCase()
      if (visited.has(k)) continue
      visited.add(k)
      out.push(item)
      walk(k)
    }
  }
  walk('')
  for (const item of input) {
    const k = normalizeVaultRelPath(item.path).toLowerCase()
    if (!visited.has(k)) out.push(item)
  }
  return out
}

function findClosestAncestorPath(path: string, candidatePaths: Set<string>): string | null {
  const norm = normalizeVaultRelPath(path)
  const segs = norm.split('/').filter(Boolean)
  for (let i = segs.length - 1; i >= 1; i -= 1) {
    const prefix = segs.slice(0, i).join('/')
    if (candidatePaths.has(prefix.toLowerCase())) {
      return prefix
    }
  }
  return null
}

function buildRowsFromState(state: VaultConfigState): DirRow[] {
  const cfg = state.config
  const rules: VaultZoneRules = {
    excludeDirs: cfg.excludeDirs || [],
    rawDirs: cfg.rawDirs || [],
    wikiRoots: cfg.wikiRoots || [],
    humanDirs: cfg.humanDirs || [],
  }

  const map = new Map<string, { path: string; explicitRole?: VaultZone }>()

  const addPath = (raw: string, explicitRole?: VaultZone) => {
    const norm = normalizeVaultRelPath(raw)
    if (!norm) return
    const lower = norm.toLowerCase()
    if (systemExcludeLower.has(lower)) return
    const existing = map.get(lower)
    if (!existing) {
      map.set(lower, { path: norm, explicitRole })
    } else if (explicitRole && !existing.explicitRole) {
      existing.explicitRole = explicitRole
    }
  }

  for (const d of state.topLevelDirs || []) addPath(d)
  for (const d of cfg.excludeDirs || []) addPath(d, 'exclude')
  for (const d of cfg.rawDirs || []) addPath(d, 'raw')
  for (const d of cfg.wikiRoots || []) addPath(d, 'wiki')
  for (const d of cfg.humanDirs || []) addPath(d, 'human')

  // Ensure parent top-level segments exist for nested configured paths
  for (const entry of Array.from(map.values())) {
    const segs = entry.path.split('/')
    if (segs.length > 1) {
      addPath(segs[0])
    }
  }

  const allKeys = new Set(map.keys())
  const nextExpanded: Record<string, boolean> = {}
  const built: DirRow[] = []

  // First pass: assign structure & raw roles sorted shallow-to-deep
  const entries = Array.from(map.values()).sort(
    (a, b) => a.path.split('/').length - b.path.split('/').length || a.path.localeCompare(b.path),
  )

  for (const entry of entries) {
    const ancestorLowerOrPath = findClosestAncestorPath(entry.path, allKeys)
    const parentEntry = ancestorLowerOrPath ? map.get(ancestorLowerOrPath.toLowerCase()) : undefined
    const parentPath = parentEntry ? parentEntry.path : null
    const depth = parentPath ? entry.path.split('/').length - 1 : 0
    const zone = resolveVaultZone(entry.path, rules) ?? 'human'
    const parentZone = parentPath ? (resolveVaultZone(parentPath, rules) ?? 'human') : null

    let role: VaultZone | null
    if (!parentPath) {
      role = zone
    } else {
      role = zone === parentZone ? null : zone
      if (role !== null && parentZone !== 'exclude') {
        nextExpanded[parentPath] = true
      }
    }

    built.push({
      path: entry.path,
      parentPath,
      depth,
      role,
      scanned: false,
      mdCount: null,
      nonMdCount: null,
      suggestedZone: null,
      reason: '',
      risks: [],
      suggestedTypeDir: null,
      suggestedNewPageDir: null,
    })
  }

  expanded.value = nextExpanded
  return sortRowsTreeOrder(built)
}

function fieldsFromConfig(cfg: VaultConfig): FormFields {
  return {
    captureDir: cfg.captureDir || '',
    clipsDir: cfg.clipsDir || '',
    newPageDir: cfg.newPageDir || '',
    typeDirs: {
      decision: cfg.typeDirs?.decision || '',
      concept: cfg.typeDirs?.concept || '',
      entity: cfg.typeDirs?.entity || '',
      synthesis: cfg.typeDirs?.synthesis || '',
    },
    schemaPath: cfg.schemaPath || '',
    indexPath: cfg.indexPath || '',
    logPath: cfg.logPath || '',
  }
}

function serializeDraftSnapshot(): string {
  return JSON.stringify({
    roles: rows.value.map((r) => [r.path, r.role]),
    fields: fields.value,
  })
}

async function loadVaultConfig(isManualReload = false) {
  if (!props.session) return
  loading.value = true
  loadError.value = null
  scanError.value = null
  saveError.value = null
  rawOriginError.value = null
  versionConflict.value = false
  try {
    const state = await api.getVaultConfig(props.session)
    configState.value = state
    lastScan.value = null
    rows.value = buildRowsFromState(state)
    fields.value = fieldsFromConfig(state.config)
    preservedMcpRawAllow.value = [...(state.config.mcpRawAllow || [])]
    extraTypesOpen.value = false
    savedSnapshot.value = serializeDraftSnapshot()
    if (isManualReload) {
      emit('reloaded', state)
      emit('toast', '已从磁盘重新读取最新配置')
    }
  } catch (err) {
    loadError.value = parseAppError(err)
  } finally {
    loading.value = false
  }
}

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen && props.session) {
      void loadVaultConfig(false)
    }
  },
  { immediate: true },
)

// ============================================================================
// Role Buckets, Live Validation & D2-A Historical Raw Protection
// ============================================================================
const roleBuckets = computed<VaultZoneRules>(() => {
  const excludeDirs: string[] = [...DEFAULT_CONFIG_EXCLUDES]
  const rawDirs: string[] = []
  const wikiRoots: string[] = []
  const humanDirs: string[] = []

  const ordered = [...rows.value].sort((a, b) => a.depth - b.depth)
  for (const row of ordered) {
    const eff = effectiveRoleOf(row)
    const parent = getParentRow(row)
    const parentEff = parent ? effectiveRoleOf(parent) : null

    if (eff === 'exclude') {
      if (parentEff !== 'exclude' && !excludeDirs.some((d) => d.toLowerCase() === row.path.toLowerCase())) {
        excludeDirs.push(row.path)
      }
    } else if (eff === 'raw') {
      if (parentEff !== 'raw' && !rawDirs.some((d) => d.toLowerCase() === row.path.toLowerCase())) {
        rawDirs.push(row.path)
      }
    } else if (eff === 'wiki') {
      if (parentEff !== 'wiki' && !wikiRoots.some((d) => d.toLowerCase() === row.path.toLowerCase())) {
        wikiRoots.push(row.path)
      }
    } else if (eff === 'human') {
      // Only record explicit human overrides inside a wiki parent; unmatched paths default to human.
      if (parentEff === 'wiki' && !humanDirs.some((d) => d.toLowerCase() === row.path.toLowerCase())) {
        humanDirs.push(row.path)
      }
    }
  }

  return { excludeDirs, rawDirs, wikiRoots, humanDirs }
})

const registeredRawMap = computed<Map<string, number>>(() => {
  const m = new Map<string, number>()
  for (const item of configState.value?.registeredRawDirs || []) {
    const norm = normalizeVaultRelPath(item.path).toLowerCase()
    if (norm) m.set(norm, (m.get(norm) || 0) + item.count)
  }
  return m
})

const d2Violations = computed<RegisteredRawDir[]>(() => {
  const list: RegisteredRawDir[] = []
  const buckets = roleBuckets.value
  for (const reg of configState.value?.registeredRawDirs || []) {
    const norm = normalizeVaultRelPath(reg.path)
    if (!norm) continue
    if (resolveVaultZone(norm, buckets) === 'wiki') {
      list.push({ path: norm, count: reg.count })
    }
  }
  return list
})

const fieldErrors = computed<Record<string, string>>(() => {
  const errs: Record<string, string> = {}
  const b = roleBuckets.value
  const f = fields.value

  const checkRawField = (key: 'captureDir' | 'clipsDir', val: string, label: string) => {
    const syntaxErr = validateVaultRelPath(val)
    if (syntaxErr) {
      errs[key] = syntaxErr
      return
    }
    const norm = normalizeVaultRelPath(val)
    if (!norm) {
      errs[key] = `请填写位于「原文」文件夹内的${label}`
      return
    }
    const zone = resolveVaultZone(norm, b)
    if (zone === 'exclude' || zone === 'wiki') {
      errs[key] = '不能放在「忽略」或「知识页」文件夹里，请换一个位置'
      return
    }
    if (zone !== 'raw') {
      const coveredByExistingRow = rows.value.some((r) => matchesVaultPrefix(norm, r.path))
      if (coveredByExistingRow) {
        errs[key] = '这个位置目前不是「原文」文件夹，请先在上方设为「原文」或换一个位置'
      }
    }
  }

  checkRawField('captureDir', f.captureDir, '随手记保存文件夹')
  checkRawField('clipsDir', f.clipsDir, '收件箱剪藏文件夹')

  const checkOptionalWikiDir = (key: string, val: string, msg: string) => {
    const syntaxErr = validateVaultRelPath(val)
    if (syntaxErr) {
      errs[key] = syntaxErr
      return
    }
    const norm = normalizeVaultRelPath(val)
    if (norm && resolveVaultZone(norm, b) !== 'wiki') {
      errs[key] = msg
    }
  }

  checkOptionalWikiDir(
    'newPageDir',
    f.newPageDir,
    '必须放在「知识页」文件夹内（不能放在原文、个人或忽略文件夹里）',
  )

  for (const item of TYPE_DIR_ITEMS) {
    checkOptionalWikiDir(
      `type_${item.key}`,
      f.typeDirs[item.key],
      `${item.label}类默认文件夹必须放在「知识页」文件夹内`,
    )
  }

  // Control files
  const schemaErr = validateVaultRelPath(f.schemaPath)
  const normSchema = normalizeVaultRelPath(f.schemaPath)
  if (schemaErr) {
    errs.schemaPath = schemaErr
  } else if (normSchema) {
    if (!/\.md$/i.test(normSchema)) {
      errs.schemaPath = '规范文件必须以 .md 结尾'
    } else {
      const z = resolveVaultZone(normSchema, b)
      if (z === 'exclude' || z === 'raw') {
        errs.schemaPath = '规范文件不能放在「忽略」或「原文」文件夹里'
      }
    }
  }

  const checkOptionalWikiMd = (key: 'indexPath' | 'logPath', val: string, msg: string) => {
    checkOptionalWikiDir(key, val, msg)
    if (!errs[key]) {
      const norm = normalizeVaultRelPath(val)
      if (norm && !/\.md$/i.test(norm)) {
        errs[key] = '文件名必须以 .md 结尾'
      }
    }
  }

  checkOptionalWikiMd(
    'indexPath',
    f.indexPath,
    '目录总览页必须放在「知识页」文件夹内，或留空关闭',
  )
  checkOptionalWikiMd(
    'logPath',
    f.logPath,
    '整理日志页必须放在「知识页」文件夹内，或留空关闭',
  )

  // Check collisions among 4 control files (schemaPath, indexPath, logPath, root SKILL.md)
  const metaFields: Array<{ key: 'schemaPath' | 'indexPath' | 'logPath'; norm: string }> = [
    { key: 'schemaPath', norm: normSchema },
    { key: 'indexPath', norm: normalizeVaultRelPath(f.indexPath) },
    { key: 'logPath', norm: normalizeVaultRelPath(f.logPath) },
  ]
  const seen = new Map<string, string>()
  seen.set('skill.md', '根目录 SKILL.md')
  for (const mf of metaFields) {
    if (!mf.norm || errs[mf.key]) continue
    const lower = mf.norm.toLowerCase()
    if (seen.has(lower)) {
      errs[mf.key] = `这个路径不能与${seen.get(lower)}重复`
    } else {
      const label = mf.key === 'schemaPath' ? '规范文件' : mf.key === 'indexPath' ? '目录总览页' : '整理日志页'
      seen.set(lower, label)
    }
  }

  return errs
})

const hasBlockers = computed(
  () =>
    d2Violations.value.length > 0
    || Object.keys(fieldErrors.value).length > 0
    || versionConflict.value
    || loading.value,
)

const isDirty = computed(() => savedSnapshot.value !== '' && serializeDraftSnapshot() !== savedSnapshot.value)

const excludedDraftCount = computed(() =>
  rows.value.filter((r) => effectiveRoleOf(r) === 'exclude').length,
)

const scannedRowCount = computed(() =>
  rows.value.filter((r) => r.scanned && effectiveRoleOf(r) !== 'exclude').length,
)

// Review Tip 1: auto-expand extra type_dirs when any of concept/entity/synthesis is non-empty,
// and HIDE the meaningless "收起其他类型" button while any of the 3 is non-empty.
const hasExtraTypeValue = computed(() =>
  EXTRA_TYPE_ITEMS.some((item) => normalizeVaultRelPath(fields.value.typeDirs[item.key]).length > 0),
)
const showExtraTypes = computed(() => extraTypesOpen.value || hasExtraTypeValue.value)

const detectedSchemaCandidate = computed<string | null>(() => {
  const candidates = lastScan.value?.schemaCandidates || []
  for (const c of candidates) {
    const norm = normalizeVaultRelPath(c)
    if (!norm) continue
    const z = resolveVaultZone(norm, roleBuckets.value)
    if (z !== 'exclude' && z !== 'raw') return norm
  }
  return null
})

const destPreviewItems = computed<Array<{ label: string; path: string }>>(() => {
  const items: Array<{ label: string; path: string }> = []
  const newPage = normalizeVaultRelPath(fields.value.newPageDir)
  if (newPage) items.push({ label: '普通新页', path: newPage })
  for (const t of TYPE_DIR_ITEMS) {
    const val = normalizeVaultRelPath(fields.value.typeDirs[t.key])
    if (val) items.push({ label: t.label, path: val })
  }
  return items
})

const visibleRows = computed(() => {
  return rows.value.filter((row) => {
    let parent = getParentRow(row)
    while (parent) {
      if (effectiveRoleOf(parent) === 'exclude') return false
      if (!expanded.value[parent.path]) return false
      parent = getParentRow(parent)
    }
    return true
  })
})

const headerStatusPill = computed(() => {
  const st = configState.value?.configStatus
  if (st === 'corrupt') return { text: '配置文件无法读取', tone: 'error' }
  if (st === 'migrated_missing') return { text: '配置文件已缺失', tone: 'error' }
  if (roleBuckets.value.wikiRoots.length === 0) return { text: '只读浏览模式', tone: 'info' }
  if (st === 'standard_default') return { text: '默认文件夹结构', tone: '' }
  return { text: `已设置 · ${roleBuckets.value.wikiRoots.length} 个知识页文件夹`, tone: 'accent' }
})

const repairDiagnosticText = computed(() => {
  const diags = configState.value?.diagnostics || []
  return diags.length > 0 ? diags[0] : '格式解析或字段校验未通过'
})

// ============================================================================
// Interactions: Role Selection, Expand/Collapse, Scan, Apply Rec, D2-A Recovery
// ============================================================================
function toggleExpand(path: string) {
  const row = findRowByPath(path)
  if (!row || effectiveRoleOf(row) === 'exclude') return
  expanded.value = { ...expanded.value, [row.path]: !expanded.value[row.path] }
}

function setRowRole(row: DirRow, targetRole: VaultZone) {
  rawOriginError.value = null
  const parent = getParentRow(row)
  if (parent) {
    const pEff = effectiveRoleOf(parent)
    if (pEff === 'exclude') return
    if (pEff === 'raw' && (targetRole === 'wiki' || targetRole === 'human')) return
    row.role = targetRole === pEff ? null : targetRole
  } else {
    row.role = targetRole
    if (targetRole === 'exclude') {
      expanded.value = { ...expanded.value, [row.path]: false }
    }
  }

  // Normalize descendants so invalid/redundant overrides are cleanly cleared
  const rowEff = effectiveRoleOf(row)
  for (const other of rows.value) {
    if (other.path === row.path) continue
    if (!matchesVaultPrefix(other.path, row.path)) continue
    if (rowEff === 'exclude') {
      expanded.value = { ...expanded.value, [other.path]: false }
    } else if (rowEff === 'raw' && (other.role === 'wiki' || other.role === 'human')) {
      other.role = null
    } else if (other.parentPath && other.parentPath.toLowerCase() === row.path.toLowerCase() && other.role === rowEff) {
      other.role = null
    }
  }
}

async function runMappingScan() {
  if (!props.session || scanning.value) return
  scanning.value = true
  scanError.value = null
  try {
    const draftExcludes = [...roleBuckets.value.excludeDirs]
    const scan = await api.scanVaultMapping(props.session, draftExcludes)
    lastScan.value = scan

    // Merge scan results into rows WITHOUT overwriting any existing user role or form fields!
    const existingByLower = new Map<string, DirRow>()
    for (const r of rows.value) {
      existingByLower.set(normalizeVaultRelPath(r.path).toLowerCase(), r)
    }

    const nextRows = [...rows.value]
    const mergedKeys = new Set<string>(existingByLower.keys())

    const sortedCandidates: VaultDirCandidate[] = [...(scan.dirs || [])].sort(
      (a, b) => a.depth - b.depth || a.path.localeCompare(b.path),
    )

    for (const cand of sortedCandidates) {
      const norm = normalizeVaultRelPath(cand.path)
      if (!norm) continue
      const lower = norm.toLowerCase()
      if (systemExcludeLower.has(lower)) continue

      const existing = existingByLower.get(lower)
      if (existing) {
        if (cand.excludedByDraft) {
          existing.scanned = false
          existing.mdCount = null
          existing.nonMdCount = null
        } else {
          existing.scanned = true
          existing.mdCount = cand.mdCount
          existing.nonMdCount = cand.nonMdCount
          existing.suggestedZone = cand.suggestedZone
          existing.reason = cand.reason || ''
          existing.risks = cand.risks || []
          existing.suggestedTypeDir = cand.suggestedTypeDir
          existing.suggestedNewPageDir = cand.suggestedNewPageDir
        }
      } else if (!cand.excludedByDraft) {
        const parentNorm = cand.parentPath ? normalizeVaultRelPath(cand.parentPath) : null
        const parentRow = parentNorm
          ? existingByLower.get(parentNorm.toLowerCase())
          : undefined
        const effectiveParentPath = parentRow
          ? parentRow.path
          : findClosestAncestorPath(norm, mergedKeys)

        const added: DirRow = {
          path: norm,
          parentPath: effectiveParentPath,
          depth: effectiveParentPath ? Math.max(1, cand.depth) : 0,
          role: effectiveParentPath ? null : 'human',
          scanned: true,
          mdCount: cand.mdCount,
          nonMdCount: cand.nonMdCount,
          suggestedZone: cand.suggestedZone,
          reason: cand.reason || '',
          risks: cand.risks || [],
          suggestedTypeDir: cand.suggestedTypeDir,
          suggestedNewPageDir: cand.suggestedNewPageDir,
        }
        nextRows.push(added)
        existingByLower.set(lower, added)
        mergedKeys.add(lower)
      }
    }

    rows.value = sortRowsTreeOrder(nextRows)
    emit('toast', '已完成只读扫描（已跳过所有「忽略」文件夹，未改动现有选择）')
  } catch (err) {
    scanError.value = parseAppError(err)
  } finally {
    scanning.value = false
  }
}

function applyRecommendations() {
  if (!lastScan.value) return
  rawOriginError.value = null
  const rec = lastScan.value.recommendedConfig
  const recRules: VaultZoneRules = {
    excludeDirs: rec.excludeDirs || [],
    rawDirs: rec.rawDirs || [],
    wikiRoots: rec.wikiRoots || [],
    humanDirs: rec.humanDirs || [],
  }

  // Snapshot all currently user-excluded directories so we NEVER overwrite them!
  const preExcluded = rows.value
    .filter((r) => effectiveRoleOf(r) === 'exclude')
    .map((r) => r.path)

  const underPreExcluded = (path: string | null | undefined): boolean => {
    const norm = normalizeVaultRelPath(path || '')
    if (!norm) return false
    return preExcluded.some((ex) => matchesVaultPrefix(norm, ex))
  }

  const nextExpanded = { ...expanded.value }

  // Pass 1: top-level rows
  for (const row of rows.value) {
    if (row.parentPath) continue
    if (underPreExcluded(row.path)) continue
    const recRole = resolveVaultZone(row.path, recRules) ?? row.suggestedZone ?? 'human'
    row.role = recRole
    if (recRole === 'exclude') {
      nextExpanded[row.path] = false
    }
  }

  // Pass 2: child rows (ordered shallow-to-deep, respecting inheritance & Exclude > Raw > LPM)
  const childRows = rows.value
    .filter((r) => Boolean(r.parentPath))
    .sort((a, b) => a.depth - b.depth)

  for (const row of childRows) {
    if (underPreExcluded(row.path)) continue
    const parent = getParentRow(row)
    const parentEff = parent ? effectiveRoleOf(parent) : 'human'
    if (parentEff === 'exclude') {
      row.role = null
      continue
    }
    const recRole = resolveVaultZone(row.path, recRules) ?? row.suggestedZone ?? parentEff
    if (parentEff === 'raw' && (recRole === 'wiki' || recRole === 'human')) {
      row.role = null
    } else if (recRole === parentEff) {
      row.role = null
    } else {
      row.role = recRole
      if (parent) nextExpanded[parent.path] = true
    }
  }

  expanded.value = nextExpanded

  // Fill recommended destination fields unless they point into a user-excluded dir
  const nextFields = {
    ...fields.value,
    typeDirs: { ...fields.value.typeDirs },
  }
  if (rec.captureDir && !underPreExcluded(rec.captureDir)) nextFields.captureDir = rec.captureDir
  if (rec.clipsDir && !underPreExcluded(rec.clipsDir)) nextFields.clipsDir = rec.clipsDir
  if (!underPreExcluded(rec.newPageDir)) nextFields.newPageDir = rec.newPageDir || ''
  for (const t of TYPE_DIR_ITEMS) {
    const recTypeDir = rec.typeDirs?.[t.key] || ''
    if (!underPreExcluded(recTypeDir)) {
      nextFields.typeDirs[t.key] = recTypeDir
    }
  }
  if (!underPreExcluded(rec.schemaPath)) nextFields.schemaPath = rec.schemaPath || ''
  if (!underPreExcluded(rec.indexPath)) nextFields.indexPath = rec.indexPath || ''
  if (!underPreExcluded(rec.logPath)) nextFields.logPath = rec.logPath || ''

  fields.value = nextFields
  emit('toast', '已填入推荐设置（保留了你设为「忽略」的文件夹）')
}

function restorePathAsRaw(targetPath: string) {
  const norm = normalizeVaultRelPath(targetPath)
  if (!norm) return
  rawOriginError.value = null

  const existing = findRowByPath(norm)
  if (existing) {
    setRowRole(existing, 'raw')
    return
  }

  // Deep unlisted historical raw dir: append directly under closest existing ancestor
  const keySet = new Set(rows.value.map((r) => normalizeVaultRelPath(r.path).toLowerCase()))
  const ancestorPath = findClosestAncestorPath(norm, keySet)
  const ancestorRow = ancestorPath ? findRowByPath(ancestorPath) : undefined
  const regCount = registeredRawMap.value.get(norm.toLowerCase()) ?? null

  const added: DirRow = {
    path: norm,
    parentPath: ancestorRow ? ancestorRow.path : null,
    depth: ancestorRow ? ancestorRow.depth + 1 : 0,
    role: 'raw',
    scanned: false,
    mdCount: regCount,
    nonMdCount: null,
    suggestedZone: 'raw',
    reason: '包含之前保存过的原文，已设为「原文」文件夹以防被 AI 改写或对外公开',
    risks: [],
    suggestedTypeDir: null,
    suggestedNewPageDir: null,
  }
  rows.value = sortRowsTreeOrder([...rows.value, added])
  if (ancestorRow) {
    expanded.value = { ...expanded.value, [ancestorRow.path]: true }
  }
}

function restoreAllD2AsRaw() {
  const violations = [...d2Violations.value]
  for (const v of violations) {
    restorePathAsRaw(v.path)
  }
  emit('toast', `已将全部 ${violations.length} 个历史原文文件夹保留为「原文」`)
}

function resetToSaved() {
  if (!configState.value) return
  rows.value = buildRowsFromState(configState.value)
  fields.value = fieldsFromConfig(configState.value.config)
  lastScan.value = null
  rawOriginError.value = null
  saveError.value = null
  versionConflict.value = false
  emit('toast', '已恢复为上次保存的目录配置')
}

async function pickSubdirForField(fieldKey: 'captureDir' | 'clipsDir' | 'newPageDir' | TypeDirKey) {
  if (!props.desktop || !props.vaultRoot || pickingField.value || saving.value) return
  pickingField.value = fieldKey
  try {
    const current =
      fieldKey === 'captureDir' || fieldKey === 'clipsDir' || fieldKey === 'newPageDir'
        ? fields.value[fieldKey]
        : fields.value.typeDirs[fieldKey]
    const picked = await api.pickWorkspaceFolder('subdir', props.vaultRoot, current || '')
    if (picked !== null) {
      const norm = normalizeVaultRelPath(picked)
      if (fieldKey === 'captureDir' || fieldKey === 'clipsDir' || fieldKey === 'newPageDir') {
        fields.value = { ...fields.value, [fieldKey]: norm }
      } else {
        fields.value = {
          ...fields.value,
          typeDirs: { ...fields.value.typeDirs, [fieldKey]: norm },
        }
      }
    }
  } catch (err) {
    saveError.value = parseAppError(err)
  } finally {
    pickingField.value = null
  }
}

function buildConfigPayload(): VaultConfig {
  const b = roleBuckets.value
  const f = fields.value
  const opt = (val: string): string | null => {
    const n = normalizeVaultRelPath(val)
    return n || null
  }

  // Keep existing MCP raw allow entries that still fall inside effective raw dirs
  const capNorm = normalizeVaultRelPath(f.captureDir)
  const clipsNorm = normalizeVaultRelPath(f.clipsDir)
  const effectiveRules: VaultZoneRules = {
    ...b,
    rawDirs: Array.from(new Set([...b.rawDirs, capNorm, clipsNorm].filter(Boolean))),
  }
  const nextMcpRawAllow = preservedMcpRawAllow.value.filter(
    (p) => resolveVaultZone(p, effectiveRules) === 'raw',
  )

  return {
    version: 1,
    wikiRoots: [...b.wikiRoots],
    rawDirs: [...b.rawDirs],
    humanDirs: [...b.humanDirs],
    excludeDirs: [...b.excludeDirs],
    captureDir: capNorm,
    clipsDir: clipsNorm,
    newPageDir: opt(f.newPageDir),
    typeDirs: {
      concept: opt(f.typeDirs.concept),
      entity: opt(f.typeDirs.entity),
      decision: opt(f.typeDirs.decision),
      synthesis: opt(f.typeDirs.synthesis),
    },
    schemaPath: opt(f.schemaPath),
    indexPath: opt(f.indexPath),
    logPath: opt(f.logPath),
    mcpRawAllow: nextMcpRawAllow,
  }
}

async function handleSave() {
  if (!props.session || !configState.value || saving.value || hasBlockers.value) return
  saving.value = true
  saveError.value = null
  rawOriginError.value = null
  versionConflict.value = false
  try {
    const payload = buildConfigPayload()
    const saved = await api.saveVaultConfig(
      props.session,
      configState.value.revision || 'none',
      payload,
    )
    configState.value = saved
    preservedMcpRawAllow.value = [...(saved.config.mcpRawAllow || [])]
    savedSnapshot.value = serializeDraftSnapshot()
    emit('saved', saved)
    emit('close')
  } catch (err) {
    const parsed = parseAppError(err)
    if (parsed.code === 'VERSION_CONFLICT') {
      versionConflict.value = true
    } else if (parsed.code === 'RAW_ORIGIN_CONFLICT') {
      rawOriginError.value = parsed.safeMessage
      // Refresh registeredRawDirs in background without discarding user draft
      try {
        const latest = await api.getVaultConfig(props.session)
        if (configState.value) {
          configState.value = {
            ...configState.value,
            registeredRawDirs: latest.registeredRawDirs,
          }
        }
      } catch {
        // Keep safeMessage visible.
      }
    } else {
      saveError.value = parsed
    }
  } finally {
    saving.value = false
  }
}

function isRoleDisabled(row: DirRow, roleId: VaultZone): boolean {
  const parent = getParentRow(row)
  if (!parent) return false
  const pEff = effectiveRoleOf(parent)
  if (pEff === 'exclude' && roleId !== 'exclude') return true
  if (pEff === 'raw' && (roleId === 'wiki' || roleId === 'human')) return true
  return false
}

function roleButtonTitle(row: DirRow, roleId: VaultZone, label: string): string {
  const parent = getParentRow(row)
  if (parent) {
    const pEff = effectiveRoleOf(parent)
    if (pEff === 'exclude' && roleId !== 'exclude') return '上层文件夹已设为「忽略」'
    if (pEff === 'raw' && (roleId === 'wiki' || roleId === 'human')) {
      return '「原文」里的子文件夹不能改为「知识页」或「个人」'
    }
  }
  return `设为${label}`
}

function onKeydown(e: KeyboardEvent) {
  if (props.open && e.key === 'Escape' && !saving.value && !pickingField.value) {
    e.preventDefault()
    emit('close')
  }
}

onMounted(() => window.addEventListener('keydown', onKeydown))
onUnmounted(() => window.removeEventListener('keydown', onKeydown))
</script>

<template>
  <div
    v-if="open"
    class="overlay-layer"
    :class="{ 'overlay-stacked': stacked }"
    role="dialog"
    aria-modal="true"
    aria-label="设置文件夹用途"
    @click.self="!saving && emit('close')"
  >
    <div class="modal-window p05-modal">
      <div class="hud-head">
        <div class="row-flex">
          <strong style="font-size:14px;">设置文件夹用途</strong>
          <span class="vault-chip" style="cursor:default;">{{ vaultName }}</span>
          <span class="pill" :class="headerStatusPill.tone">{{ headerStatusPill.text }}</span>
        </div>
        <button
          type="button"
          class="icon-btn"
          aria-label="关闭设置文件夹用途"
          :disabled="saving"
          @click="emit('close')"
        >
          <UiIcon name="close" size="sm" />
        </button>
      </div>

      <div class="modal-body">
        <div class="notice accent row-flex" style="flex-wrap:nowrap;align-items:flex-start;">
          <span style="color:var(--accent);display:inline-flex;flex:none;margin-top:2px;"><UiIcon name="shield" size="sm" /></span>
          <span>这里只告诉 Wikra 每个文件夹的用途，不会移动文件、不会改动原文，也不影响 Obsidian 双链。</span>
        </div>

        <ErrorNotice v-if="loadError" :error="loadError" />

        <div v-if="loading && !configState" class="hint" style="padding:12px 2px;">
          正在读取当前知识库文件夹列表…
        </div>

        <template v-else-if="configState">
          <!-- Repair Banners (Strictly distinguish Corrupt vs MigratedMissing) -->
          <div v-if="configState.configStatus === 'corrupt'" class="notice error row-between" role="alert">
            <span style="flex:1 1 300px;">
              <strong>正在修复损坏的配置文件（<code class="mono">{{ configState.configPath }}</code>）：</strong>
              {{ repairDiagnosticText }}。核对下方文件夹用途并保存，即可修复配置。
            </span>
            <button
              type="button"
              class="btn xs"
              :disabled="loading"
              @click="loadVaultConfig(true)"
            >重新读取磁盘文件</button>
          </div>

          <div
            v-else-if="configState.configStatus === 'migrated_missing'"
            class="notice error row-between"
            role="alert"
          >
            <span style="flex:1 1 300px;">
              <strong>此前启用的配置文件已缺失（<code class="mono">{{ configState.configPath }}</code>）：</strong>
              核对下方文件夹用途并保存，即可重新生成配置并恢复 AI 整理与外部只读访问。
            </span>
            <button
              type="button"
              class="btn xs"
              :disabled="loading"
              @click="loadVaultConfig(true)"
            >重新检测磁盘文件</button>
          </div>

          <div
            v-else-if="configState.diagnostics.length > 0"
            class="notice info"
            role="status"
          >
            <strong>配置文件提示：</strong>{{ configState.diagnostics.join('；') }}
          </div>

          <!-- D2-A Multi-Directory Historical Raw Origin Conflict Blocker -->
          <div v-if="d2Violations.length > 0" class="notice error" role="alert">
            <div class="row-between">
              <strong>
                无法保存（原文保护）：以下 {{ d2Violations.length }} 个文件夹存有之前保存的原文素材，请保留为「原文」后再保存
              </strong>
              <button
                v-if="d2Violations.length >= 2"
                type="button"
                class="btn danger-outline xs"
                @click="restoreAllD2AsRaw"
              >全部保留为原文</button>
            </div>
            <div class="d2-list">
              <div v-for="v in d2Violations" :key="v.path" class="d2-item">
                <span>
                  <code class="mono">{{ v.path }}/</code>
                  （含 {{ v.count }} 篇已保存原文{{ findRowByPath(v.path) ? '' : ' · 深层子文件夹' }}）
                </span>
                <button
                  type="button"
                  class="btn danger-outline xs"
                  @click="restorePathAsRaw(v.path)"
                >{{ findRowByPath(v.path) ? `恢复 ${v.path}/ 为原文` : `将 ${v.path}/ 设为原文` }}</button>
              </div>
            </div>
          </div>

          <!-- Backend RAW_ORIGIN_CONFLICT fallback banner -->
          <div v-if="rawOriginError && d2Violations.length === 0" class="notice error" role="alert">
            <strong>无法保存（原文保护）：</strong>{{ rawOriginError }}
          </div>

          <!-- Concurrent Version Conflict Banner -->
          <div v-if="versionConflict" class="notice warning row-between" role="alert">
            <span style="flex:1 1 280px;">
              <strong>配置文件已被外部更新：</strong>
              <code class="mono">{{ configState.configPath }}</code> 在磁盘上已被外部更新，为防覆盖你的手动修改，本次未保存。
            </span>
            <button
              type="button"
              class="btn primary xs"
              :disabled="loading"
              @click="loadVaultConfig(true)"
            >重新加载磁盘配置</button>
          </div>

          <ErrorNotice v-if="scanError" :error="scanError" />
          <ErrorNotice v-if="saveError" :error="saveError" />

          <!-- Step 1 & Step 2 Privacy-First Scan Bar -->
          <div class="step-bar">
            <div class="step-copy">
              <span class="step-num">1</span>
              <span>
                <strong>先选「忽略」再扫描：</strong>
                先把不想让 Wikra 碰的隐私文件夹设为「忽略」（已选 {{ excludedDraftCount }} 个），再点扫描；扫描时会直接跳过，不会读取里面的文件名和内容。
              </span>
            </div>
            <div class="row-flex">
              <button
                type="button"
                class="btn sm"
                :disabled="scanning || loading"
                @click="runMappingScan"
              >
                <UiIcon name="search" size="sm" />
                {{ scanning ? '正在只读扫描…' : lastScan ? '重新扫描建议' : '扫描并给出建议' }}
              </button>
              <button
                v-if="lastScan"
                type="button"
                class="btn active-toggle sm"
                :disabled="scanning"
                @click="applyRecommendations"
              >填入推荐建议</button>
            </div>
          </div>

          <div v-if="lastScan" class="row-between" style="font-size:12px;">
            <span class="hint">
              已分析 {{ scannedRowCount }} 个文件夹，跳过 {{ excludedDraftCount }} 个「忽略」文件夹。
              <strong>扫描不会自动改动你的现有设置</strong>，点「填入推荐建议」也只会填进草稿并跳过已忽略的文件夹。
            </span>
            <span class="hint">生效顺序：忽略 &gt; 原文 &gt; 知识页 / 个人</span>
          </div>

          <!-- Directory Role List -->
          <div class="dir-table">
            <div
              v-for="row in visibleRows"
              :key="row.path"
              class="dir-row"
              :class="{
                'is-child': Boolean(row.parentPath),
                'is-excluded': effectiveRoleOf(row) === 'exclude',
                'has-conflict': effectiveRoleOf(row) === 'wiki' && (registeredRawMap.get(row.path.toLowerCase()) || 0) > 0,
              }"
            >
              <div class="dir-row-top">
                <div class="dir-row-id">
                  <button
                    v-if="hasChildren(row.path)"
                    type="button"
                    class="icon-btn"
                    style="width:20px;height:20px;"
                    :disabled="effectiveRoleOf(row) === 'exclude'"
                    :title="effectiveRoleOf(row) === 'exclude' ? '已忽略的文件夹不会展开' : '展开或折叠子文件夹'"
                    aria-label="展开或折叠子文件夹"
                    @click="toggleExpand(row.path)"
                  >
                    <UiIcon
                      :name="effectiveRoleOf(row) !== 'exclude' && expanded[row.path] ? 'chevronDown' : 'chevronRight'"
                      size="sm"
                    />
                  </button>
                  <span v-else style="width:20px;display:inline-block;flex:none;" />

                  <span style="color:var(--muted);display:inline-flex;">
                    <UiIcon
                      :name="effectiveRoleOf(row) !== 'exclude' && hasChildren(row.path) && expanded[row.path] ? 'folderOpen' : 'folder'"
                      size="sm"
                    />
                  </span>

                  <span class="dir-path">{{ row.path }}/</span>

                  <span v-if="effectiveRoleOf(row) === 'exclude'" class="pill">已忽略</span>
                  <span v-else-if="row.scanned && row.mdCount !== null" class="pill">{{ row.mdCount }} 篇</span>
                  <span v-else class="pill">待扫描</span>

                  <span v-if="row.parentPath && row.role === null" class="pill">跟随上层</span>
                  <span
                    v-if="(registeredRawMap.get(row.path.toLowerCase()) || 0) > 0"
                    class="pill info"
                  >含 {{ registeredRawMap.get(row.path.toLowerCase()) }} 篇原文</span>
                </div>

                <div class="role-seg" role="group" :aria-label="`${row.path} 文件夹用途`">
                  <button
                    v-for="opt in ZONE_OPTIONS"
                    :key="opt.id"
                    type="button"
                    :class="effectiveRoleOf(row) === opt.id ? `active-${opt.id}` : ''"
                    :disabled="isRoleDisabled(row, opt.id)"
                    :title="roleButtonTitle(row, opt.id, opt.label)"
                    @click="setRowRole(row, opt.id)"
                  >{{ opt.label }}</button>
                </div>
              </div>

              <div class="dir-row-sub">
                <template v-if="effectiveRoleOf(row) === 'exclude'">
                  <span>已忽略 · 不扫描、不搜索、不交给 AI</span>
                </template>
                <template
                  v-else-if="effectiveRoleOf(row) === 'wiki' && (registeredRawMap.get(row.path.toLowerCase()) || 0) > 0"
                >
                  <span class="pill error">
                    含 {{ registeredRawMap.get(row.path.toLowerCase()) }} 篇原文
                  </span>
                  <span style="color:var(--error);">里面有之前保存过的原文，请保持为「原文」</span>
                </template>
                <template v-else-if="getParentRow(row) && effectiveRoleOf(getParentRow(row)!) === 'raw'">
                  <span>属于「原文」的子文件夹，不能改为「知识页」或「个人」（如需隐藏可改为「忽略」）</span>
                </template>
                <template v-else-if="row.scanned">
                  <span
                    v-for="rk in row.risks"
                    :key="rk.kind"
                    class="pill"
                    :class="RISK_META[rk.kind]?.tone || ''"
                    :title="rk.detail + (rk.samples.length ? `\n示例：${rk.samples.slice(0, 3).join('、')}` : '')"
                  >{{ RISK_META[rk.kind]?.label || rk.label }}</span>
                  <span
                    v-if="row.suggestedZone && row.suggestedZone !== effectiveRoleOf(row)"
                    class="pill accent"
                  >建议：{{ ZONE_LABELS[row.suggestedZone] }}</span>
                  <span v-else-if="row.suggestedZone" class="pill success">符合建议</span>
                  <span v-if="row.reason">{{ row.reason }}</span>
                </template>
                <template v-else>
                  <span>尚未扫描；你可以直接选定用途，或先标好「忽略」再点上方扫描</span>
                </template>
              </div>
            </div>

            <div v-if="visibleRows.length === 0" class="dir-row">
              <span class="hint">当前知识库里还没有子文件夹，你可以直接在下方填写默认保存位置。</span>
            </div>
          </div>

          <!-- Key Destinations & Control Files -->
          <div class="section-box">
            <div class="row-between">
              <strong style="font-size:13px;">默认保存位置与辅助文件</strong>
              <span class="hint">填写知识库内的相对路径；目录总览和整理日志留空则关闭</span>
            </div>

            <div class="form-grid">
              <div class="field">
                <label for="vm-capture-dir">
                  <span>随手记保存文件夹</span>
                  <span class="hint">须在「原文」文件夹内</span>
                </label>
                <div class="field-row">
                  <input
                    id="vm-capture-dir"
                    v-model="fields.captureDir"
                    type="text"
                    class="mono"
                    spellcheck="false"
                    placeholder="例如：00-inbox 或 raw/notes"
                    :class="{ invalid: Boolean(fieldErrors.captureDir) }"
                  >
                  <button
                    v-if="desktop"
                    type="button"
                    class="btn xs"
                    :disabled="pickingField !== null"
                    @click="pickSubdirForField('captureDir')"
                  >选择</button>
                </div>
                <span v-if="fieldErrors.captureDir" class="field-err">{{ fieldErrors.captureDir }}</span>
              </div>

              <div class="field">
                <label for="vm-clips-dir">
                  <span>收件箱剪藏文件夹</span>
                  <span class="hint">须在「原文」文件夹内</span>
                </label>
                <div class="field-row">
                  <input
                    id="vm-clips-dir"
                    v-model="fields.clipsDir"
                    type="text"
                    class="mono"
                    spellcheck="false"
                    placeholder="例如：00-inbox/clips 或 raw/clips"
                    :class="{ invalid: Boolean(fieldErrors.clipsDir) }"
                  >
                  <button
                    v-if="desktop"
                    type="button"
                    class="btn xs"
                    :disabled="pickingField !== null"
                    @click="pickSubdirForField('clipsDir')"
                  >选择</button>
                </div>
                <span v-if="fieldErrors.clipsDir" class="field-err">{{ fieldErrors.clipsDir }}</span>
              </div>

              <div class="field">
                <label for="vm-new-page-dir">
                  <span>新建知识页默认文件夹</span>
                  <span class="hint">按主题分目录时建议统一存放</span>
                </label>
                <div class="field-row">
                  <input
                    id="vm-new-page-dir"
                    v-model="fields.newPageDir"
                    type="text"
                    class="mono"
                    spellcheck="false"
                    placeholder="例如：70-knowledge/_wikra"
                    :class="{ invalid: Boolean(fieldErrors.newPageDir) }"
                  >
                  <button
                    v-if="desktop"
                    type="button"
                    class="btn xs"
                    :disabled="pickingField !== null"
                    @click="pickSubdirForField('newPageDir')"
                  >选择</button>
                </div>
                <span v-if="fieldErrors.newPageDir" class="field-err">{{ fieldErrors.newPageDir }}</span>
                <span v-else class="field-help">AI 新建的知识页会统一存到这里，不会乱建子目录</span>
              </div>

              <div class="field">
                <label for="vm-type-decision">
                  <span>决策类知识页默认文件夹</span>
                  <button
                    v-if="fields.typeDirs.decision"
                    type="button"
                    class="btn quiet xs"
                    @click="fields.typeDirs.decision = ''"
                  >清空</button>
                </label>
                <div class="field-row">
                  <input
                    id="vm-type-decision"
                    v-model="fields.typeDirs.decision"
                    type="text"
                    class="mono"
                    spellcheck="false"
                    placeholder="例如：30-decisions 或 wiki/decisions"
                    :class="{ invalid: Boolean(fieldErrors.type_decision) }"
                  >
                  <button
                    v-if="desktop"
                    type="button"
                    class="btn xs"
                    :disabled="pickingField !== null"
                    @click="pickSubdirForField('decision')"
                  >选择</button>
                </div>
                <span v-if="fieldErrors.type_decision" class="field-err">{{ fieldErrors.type_decision }}</span>
                <span v-else class="field-help">批量补全页面属性时，也会据此识别「决策」类页面</span>
              </div>

              <!-- Collapsible extra type_dirs (concept / entity / synthesis) -->
              <div class="field full">
                <div class="row-between">
                  <span class="hint">其他类型的默认文件夹（概念 / 实体 / 综述，留空则存到上方默认文件夹）</span>
                  <button
                    v-if="!hasExtraTypeValue"
                    type="button"
                    class="btn quiet xs"
                    @click="extraTypesOpen = !extraTypesOpen"
                  >
                    <UiIcon :name="showExtraTypes ? 'chevronDown' : 'chevronRight'" size="sm" />
                    {{ showExtraTypes ? '收起其他类型' : '展开其他类型（概念 / 实体 / 综述）' }}
                  </button>
                  <span v-else class="pill">已自定义分类存放</span>
                </div>

                <div v-if="showExtraTypes" class="extra-types-box">
                  <div class="form-grid">
                    <div v-for="t in EXTRA_TYPE_ITEMS" :key="t.key" class="field">
                      <label :for="`vm-type-${t.key}`">
                        <span>{{ t.fieldTitle }}</span>
                        <button
                          v-if="fields.typeDirs[t.key]"
                          type="button"
                          class="btn quiet xs"
                          @click="fields.typeDirs[t.key] = ''"
                        >清空</button>
                      </label>
                      <div class="field-row">
                        <input
                          :id="`vm-type-${t.key}`"
                          v-model="fields.typeDirs[t.key]"
                          type="text"
                          class="mono"
                          spellcheck="false"
                          placeholder="留空则存到上方的新建知识页默认文件夹"
                          :class="{ invalid: Boolean(fieldErrors[`type_${t.key}`]) }"
                        >
                        <button
                          v-if="desktop"
                          type="button"
                          class="btn xs"
                          :disabled="pickingField !== null"
                          @click="pickSubdirForField(t.key)"
                        >选择</button>
                      </div>
                      <span v-if="fieldErrors[`type_${t.key}`]" class="field-err">
                        {{ fieldErrors[`type_${t.key}`] }}
                      </span>
                    </div>
                  </div>
                </div>
              </div>

              <div class="field full">
                <label for="vm-schema-path">
                  <span>整理规则说明文件（SCHEMA.md，可选）</span>
                  <button
                    v-if="detectedSchemaCandidate && normalizeVaultRelPath(fields.schemaPath) !== detectedSchemaCandidate"
                    type="button"
                    class="btn active-toggle xs"
                    @click="fields.schemaPath = detectedSchemaCandidate"
                  >填入已发现路径（{{ detectedSchemaCandidate }}）</button>
                </label>
                <input
                  id="vm-schema-path"
                  v-model="fields.schemaPath"
                  type="text"
                  class="mono"
                  spellcheck="false"
                  placeholder="选填，例如：SCHEMA.md 或 70-knowledge/SCHEMA.md"
                  :class="{ invalid: Boolean(fieldErrors.schemaPath) }"
                >
                <span v-if="fieldErrors.schemaPath" class="field-err">{{ fieldErrors.schemaPath }}</span>
              </div>

              <div class="field">
                <label for="vm-index-path">
                  <span>目录总览页（可选）</span>
                  <button
                    v-if="fields.indexPath"
                    type="button"
                    class="btn quiet xs"
                    @click="fields.indexPath = ''"
                  >留空关闭</button>
                </label>
                <input
                  id="vm-index-path"
                  v-model="fields.indexPath"
                  type="text"
                  class="mono"
                  spellcheck="false"
                  placeholder="留空则关闭自动目录页维护"
                  :class="{ invalid: Boolean(fieldErrors.indexPath) }"
                >
                <span v-if="fieldErrors.indexPath" class="field-err">{{ fieldErrors.indexPath }}</span>
                <span v-else class="field-help">
                  {{ normalizeVaultRelPath(fields.indexPath) ? '已开启：AI 整理后会自动更新这份目录页' : '已关闭（不自动维护目录总览页）' }}
                </span>
              </div>

              <div class="field">
                <label for="vm-log-path">
                  <span>整理日志页（可选）</span>
                  <button
                    v-if="fields.logPath"
                    type="button"
                    class="btn quiet xs"
                    @click="fields.logPath = ''"
                  >留空关闭</button>
                </label>
                <input
                  id="vm-log-path"
                  v-model="fields.logPath"
                  type="text"
                  class="mono"
                  spellcheck="false"
                  placeholder="留空则关闭自动整理日志页"
                  :class="{ invalid: Boolean(fieldErrors.logPath) }"
                >
                <span v-if="fieldErrors.logPath" class="field-err">{{ fieldErrors.logPath }}</span>
                <span v-else class="field-help">
                  {{ normalizeVaultRelPath(fields.logPath) ? '已开启：每次整理后会自动追加一条记录' : '已关闭（不自动记录整理日志）' }}
                </span>
              </div>
            </div>
          </div>

          <!-- Real-Time Effective Preview 4-Cell Card -->
          <div class="section-box" style="background:var(--surface-raised);">
            <div class="row-between">
              <strong style="font-size:13px;">保存前生效预览</strong>
              <span class="hint">
                实时反映上方修改，确认无误后再写入 <code class="mono">{{ configState.configPath }}</code>
              </span>
            </div>
            <div class="preview-grid">
              <div class="preview-cell">
                <span class="preview-cell-title">AI 可整理的知识页文件夹</span>
                <div class="preview-chips">
                  <template v-if="roleBuckets.wikiRoots.length > 0">
                    <span v-for="w in roleBuckets.wikiRoots" :key="w" class="path-chip wiki">{{ w }}/</span>
                  </template>
                  <span v-else class="pill warning">未指定（只读浏览模式 · AI 不会改写任何文件夹）</span>
                </div>
              </div>

              <div class="preview-cell">
                <span class="preview-cell-title">新知识页存放位置</span>
                <div class="preview-chips" style="font-size:12px;">
                  <template v-if="destPreviewItems.length > 0">
                    <span v-for="(item, idx) in destPreviewItems" :key="item.label">
                      <template v-if="idx > 0"> · </template>
                      {{ item.label }} → <code class="mono">{{ item.path }}/</code>
                    </span>
                  </template>
                  <span v-else class="hint">未指定新建位置（AI 只会更新已有的知识页）</span>
                </div>
              </div>

              <div class="preview-cell">
                <span class="preview-cell-title">外部 AI 工具（MCP）默认可读范围</span>
                <div class="preview-chips">
                  <template v-if="roleBuckets.wikiRoots.length > 0">
                    <span class="hint">默认仅开放：</span>
                    <span v-for="w in roleBuckets.wikiRoots" :key="w" class="path-chip wiki">{{ w }}/</span>
                    <span class="hint">及页内附带的原文引文</span>
                  </template>
                  <span v-else class="pill warning">已暂停外部读取（外部 AI 读不到任何文件）</span>
                </div>
              </div>

              <div class="preview-cell">
                <span class="preview-cell-title">已忽略的文件夹（不扫描、不搜索、不对外公开）</span>
                <div class="preview-chips">
                  <span v-for="ex in roleBuckets.excludeDirs" :key="ex" class="path-chip exclude">{{ ex }}</span>
                </div>
              </div>
            </div>
          </div>
        </template>
      </div>

      <div class="hud-foot">
        <span class="hint">
          设置保存在 <code class="mono">{{ configState?.configPath || '.wikra/config.json' }}</code>，不移动文件也不改动原文
        </span>
        <div class="row-flex">
          <button
            v-if="isDirty"
            type="button"
            class="btn quiet sm"
            :disabled="saving"
            @click="resetToSaved"
          >恢复已保存配置</button>
          <button
            type="button"
            class="btn sm"
            :disabled="saving"
            @click="emit('close')"
          >取消</button>
          <button
            type="button"
            class="btn primary sm"
            :disabled="hasBlockers || saving || !configState"
            @click="handleSave"
          >{{ saving ? '正在保存…' : '保存文件夹设置' }}</button>
        </div>
      </div>
    </div>
  </div>
</template>
