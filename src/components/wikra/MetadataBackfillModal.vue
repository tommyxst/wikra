<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { api } from '../../api/client'
import { parseAppError, type UiError } from '../../api/errors'
import { computeLineDiff } from '../../lineDiff'
import ErrorNotice from '../ErrorNotice.vue'
import UiIcon from '../../UiIcon.vue'
import type {
  ChangesetItem,
  MetadataBackfillApplyResult,
  MetadataBackfillPage,
  MetadataBackfillPreview,
  MetadataBackfillSelection,
  MetadataManualPage,
  MetadataSkippedPage,
} from '../../m2'
import { shortChangesetId } from '../../utils/wikra'

interface DiffDisplayLine {
  lineNo: number
  kind: 'ctx' | 'add' | 'comment'
  text: string
}

const props = defineProps<{
  open: boolean
  session: string
  wikiRoots: string[]
}>()

const emit = defineEmits<{
  close: []
  openWiki: [path: string]
  scanned: [pendingCount: number]
  applied: [result: MetadataBackfillApplyResult]
  reverted: [changesetId: string]
  toast: [message: string]
}>()

const loading = ref(false)
const applying = ref(false)
const reverting = ref(false)
const loadError = ref<UiError | null>(null)
const applyError = ref<UiError | null>(null)
const conflictMessage = ref<string | null>(null)

const preview = ref<MetadataBackfillPreview | null>(null)
const activeScope = ref<string>('all')
const selectedPath = ref<string>('')
const skipExpanded = ref(false)

// Checked state per candidate path: map path -> Set<'type' | 'created'>
const checkedFieldsByPath = ref<Record<string, Array<'type' | 'created'>>>({})
// Paths already applied in this modal session (prevents duplicate submit)
const appliedPaths = ref<Record<string, boolean>>({})
const appliedRecord = ref<{ changeset: ChangesetItem; updatedCount: number } | null>(null)

const effectiveRoots = computed(() => {
  const fromPreview = preview.value?.wikiRoots || []
  return fromPreview.length > 0 ? fromPreview : props.wikiRoots
})

function initCheckedFromPreview(data: MetadataBackfillPreview) {
  const next: Record<string, Array<'type' | 'created'>> = {}
  for (const page of data.candidates) {
    next[page.path] = page.suggestions.map((s) => s.field)
  }
  checkedFieldsByPath.value = next
  appliedPaths.value = {}
}

async function runPreviewScan(keepAppliedBanner = false) {
  if (!props.session) return
  loading.value = true
  loadError.value = null
  applyError.value = null
  conflictMessage.value = null
  if (!keepAppliedBanner) {
    appliedRecord.value = null
  }
  try {
    const data = await api.previewVaultMetadata(props.session)
    preview.value = data
    initCheckedFromPreview(data)
    if (activeScope.value !== 'all' && !data.wikiRoots.includes(activeScope.value)) {
      activeScope.value = 'all'
    }
    emit('scanned', data.candidates.length)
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
      activeScope.value = 'all'
      skipExpanded.value = false
      void runPreviewScan(false)
    }
  },
  { immediate: true },
)

// ============================================================================
// Scope-Synchronized Lists (What-you-see-is-what-you-submit)
// ============================================================================
const pendingCandidatesInScope = computed<MetadataBackfillPage[]>(() => {
  const list = preview.value?.candidates || []
  return list.filter(
    (c) =>
      !appliedPaths.value[c.path]
      && (activeScope.value === 'all' || c.wikiRoot === activeScope.value),
  )
})

const totalRemainingPending = computed(() =>
  (preview.value?.candidates || []).filter((c) => !appliedPaths.value[c.path]).length,
)

const manualOnlyInScope = computed<MetadataManualPage[]>(() => {
  const list = preview.value?.manualOnly || []
  return list.filter((m) => activeScope.value === 'all' || m.wikiRoot === activeScope.value)
})

const skippedInScope = computed<MetadataSkippedPage[]>(() => {
  const list = preview.value?.skipped || []
  return list.filter((s) => activeScope.value === 'all' || s.wikiRoot === activeScope.value)
})

const checkedPendingInScope = computed<MetadataBackfillPage[]>(() =>
  pendingCandidatesInScope.value.filter(
    (c) => (checkedFieldsByPath.value[c.path] || []).length > 0,
  ),
)

const isZeroCandidatesOverall = computed(
  () =>
    !loading.value
    && preview.value !== null
    && preview.value.candidates.length === 0
    && !appliedRecord.value,
)

// Keep selectedPath valid whenever scope or pending list changes
watch(
  [pendingCandidatesInScope, manualOnlyInScope],
  ([pending, manual]) => {
    const stillVisible =
      pending.some((p) => p.path === selectedPath.value)
      || manual.some((m) => m.path === selectedPath.value)
    if (!stillVisible) {
      selectedPath.value = pending[0]?.path || manual[0]?.path || ''
    }
  },
  { immediate: true },
)

const activeCandidate = computed<MetadataBackfillPage | null>(
  () => pendingCandidatesInScope.value.find((p) => p.path === selectedPath.value) || null,
)

const activeManualPage = computed<MetadataManualPage | null>(
  () =>
    activeCandidate.value
      ? null
      : (manualOnlyInScope.value.find((m) => m.path === selectedPath.value) || null),
)

// ============================================================================
// Checkbox Selection Helpers
// ============================================================================
function isFieldChecked(path: string, field: 'type' | 'created'): boolean {
  return (checkedFieldsByPath.value[path] || []).includes(field)
}

function isPageChecked(path: string): boolean {
  return (checkedFieldsByPath.value[path] || []).length > 0
}

function toggleField(page: MetadataBackfillPage, field: 'type' | 'created', checked: boolean) {
  const current = new Set<'type' | 'created'>(checkedFieldsByPath.value[page.path] || [])
  if (checked) current.add(field)
  else current.delete(field)
  checkedFieldsByPath.value = {
    ...checkedFieldsByPath.value,
    [page.path]: Array.from(current),
  }
  selectedPath.value = page.path
}

function togglePage(page: MetadataBackfillPage, checked: boolean) {
  checkedFieldsByPath.value = {
    ...checkedFieldsByPath.value,
    [page.path]: checked ? page.suggestions.map((s) => s.field) : [],
  }
  selectedPath.value = page.path
}

function selectAllInScope() {
  const next = { ...checkedFieldsByPath.value }
  for (const page of pendingCandidatesInScope.value) {
    next[page.path] = page.suggestions.map((s) => s.field)
  }
  checkedFieldsByPath.value = next
}

function clearAllInScope() {
  const next = { ...checkedFieldsByPath.value }
  for (const page of pendingCandidatesInScope.value) {
    next[page.path] = []
  }
  checkedFieldsByPath.value = next
}

// ============================================================================
// Local Frontmatter Diff Preview (Live Response to Checked Fields)
// ============================================================================
function buildCandidateDiffPreview(
  page: MetadataBackfillPage,
  checkedFields: Array<'type' | 'created'>,
): { diffLines: DiffDisplayLine[]; bodyPreview: string } {
  const checkedSet = new Set(checkedFields)
  const selectedSug = page.suggestions.filter((s) => checkedSet.has(s.field))
  const cleanBefore = (page.beforeHead || '').replace(/^\uFEFF/, '').replaceAll('\r\n', '\n')
  const beforeLines = cleanBefore.length > 0 ? cleanBefore.split('\n') : []
  const diffLines: DiffDisplayLine[] = []
  let lineNo = 1

  if (!page.hasFrontmatter) {
    if (selectedSug.length > 0) {
      diffLines.push({ lineNo: lineNo++, kind: 'add', text: '---' })
      for (const s of selectedSug) {
        diffLines.push({ lineNo: lineNo++, kind: 'add', text: `${s.field}: ${s.value}` })
      }
      diffLines.push({ lineNo: lineNo++, kind: 'add', text: '---' })
      diffLines.push({ lineNo: lineNo++, kind: 'add', text: '' })
    }
    for (const ln of beforeLines) {
      diffLines.push({ lineNo: lineNo++, kind: 'ctx', text: ln })
    }
    return { diffLines, bodyPreview: '' }
  }

  // Existing Frontmatter: locate opening & closing --- fence
  const firstNonEmpty = beforeLines.findIndex((l) => l.trim().length > 0)
  let closeIdx = -1
  if (firstNonEmpty === 0 && beforeLines[0].trim() === '---') {
    for (let i = 1; i < beforeLines.length; i += 1) {
      if (/^(?:---|\.\.\.)\s*$/.test(beforeLines[i])) {
        closeIdx = i
        break
      }
    }
  }

  if (closeIdx > 0) {
    for (let i = 0; i < closeIdx; i += 1) {
      const text = beforeLines[i]
      const isComment = /^\s*#/.test(text)
      diffLines.push({ lineNo: lineNo++, kind: isComment ? 'comment' : 'ctx', text })
    }
    for (const s of selectedSug) {
      diffLines.push({ lineNo: lineNo++, kind: 'add', text: `${s.field}: ${s.value}` })
    }
    diffLines.push({ lineNo: lineNo++, kind: 'ctx', text: beforeLines[closeIdx] })
    const bodyRest = beforeLines.slice(closeIdx + 1).join('\n').trim()
    return { diffLines, bodyPreview: bodyRest }
  }

  // Fallback to backend beforeHead/afterHead diff if frontmatter fence was truncated
  const cleanAfter = (page.afterHead || '').replace(/^\uFEFF/, '').replaceAll('\r\n', '\n')
  const computedDiff = computeLineDiff(cleanBefore, selectedSug.length > 0 ? cleanAfter : cleanBefore)
  for (const row of computedDiff.rows) {
    if (row.kind === 'del') continue
    diffLines.push({
      lineNo: lineNo++,
      kind: row.kind === 'add' ? 'add' : /^\s*#/.test(row.text) ? 'comment' : 'ctx',
      text: row.text,
    })
  }
  return { diffLines, bodyPreview: '' }
}

const activeDiffPreview = computed(() => {
  const page = activeCandidate.value
  if (!page) return null
  return buildCandidateDiffPreview(page, checkedFieldsByPath.value[page.path] || [])
})

function fidelityBadgesFor(page: MetadataBackfillPage): string[] {
  const badges: string[] = []
  if (!page.hasFrontmatter) badges.push('文件开头新建页头')
  if (page.hasBom) badges.push('保留 UTF-8 BOM')
  badges.push(page.lineEnding === 'crlf' ? '保留 CRLF 换行' : '保留 LF 换行')
  if (page.hasCommentsOrCustomFields) badges.push('保留注释与插件字段')
  else if (!page.hasFrontmatter) badges.push('正文与编码换行原样保留')
  return badges
}

function skippedMeta(sk: MetadataSkippedPage): { label: string; tone: string } {
  switch (sk.reasonKind) {
    case 'unclosed_block':
      return { label: '保护块未闭合', tone: 'error' }
    case 'managed_false':
      return { label: '已设为人工托管', tone: 'info' }
    case 'complex_yaml':
      return { label: '复杂 YAML 页头', tone: 'warning' }
    default:
      return { label: sk.reasonLabel || '已安全跳过', tone: '' }
  }
}

// ============================================================================
// Apply & Revert Actions
// ============================================================================
async function handleApply() {
  if (!props.session || !preview.value || applying.value) return
  const targets = checkedPendingInScope.value
  if (targets.length === 0) return

  const selections: MetadataBackfillSelection[] = targets
    .map((page) => ({
      path: page.path,
      expectedHash: page.expectedHash,
      fields: [...(checkedFieldsByPath.value[page.path] || [])],
    }))
    .filter((sel) => sel.fields.length > 0)

  if (selections.length === 0) return

  applying.value = true
  applyError.value = null
  conflictMessage.value = null
  try {
    const result = await api.applyVaultMetadata(
      props.session,
      preview.value.configRevision,
      selections,
    )

    // Mark submitted paths as applied immediately to prevent double-submit
    const nextApplied = { ...appliedPaths.value }
    for (const sel of selections) {
      nextApplied[sel.path] = true
    }
    appliedPaths.value = nextApplied

    if (result.changeset && result.updatedCount > 0) {
      appliedRecord.value = {
        changeset: result.changeset,
        updatedCount: result.updatedCount,
      }
      emit('toast', `已补齐 ${result.updatedCount} 篇页头，可在整理历史中按页撤销`)
    } else {
      emit('toast', '所选页面元信息已是最新，无需写入')
    }

    emit('scanned', totalRemainingPending.value)
    emit('applied', result)
  } catch (err) {
    const parsed = parseAppError(err)
    if (parsed.code === 'VERSION_CONFLICT') {
      conflictMessage.value = parsed.safeMessage
    } else {
      applyError.value = parsed
    }
  } finally {
    applying.value = false
  }
}

async function handleRevertApplied() {
  const rec = appliedRecord.value
  if (!props.session || !rec || reverting.value) return
  reverting.value = true
  applyError.value = null
  try {
    await api.revertChangeset(props.session, rec.changeset.id)
    const revertedId = rec.changeset.id
    appliedRecord.value = null
    emit('reverted', revertedId)
    emit('toast', '已按页撤销本次元信息补齐，页头已还原')
    await runPreviewScan(false)
  } catch (err) {
    applyError.value = parseAppError(err)
  } finally {
    reverting.value = false
  }
}

function handleOpenManualPage(path: string) {
  emit('openWiki', path)
  emit('close')
}

function onKeydown(e: KeyboardEvent) {
  if (props.open && e.key === 'Escape' && !applying.value && !reverting.value) {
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
    role="dialog"
    aria-modal="true"
    aria-label="原位元信息体检与补齐"
    @click.self="!applying && !reverting && emit('close')"
  >
    <div class="modal-window p05-modal wide">
      <div class="hud-head">
        <div class="row-flex">
          <strong style="font-size:14px;">原位元信息体检与补齐</strong>
          <span class="pill accent">仅限有效知识目录普通页</span>
        </div>
        <button
          type="button"
          class="icon-btn"
          aria-label="关闭元信息体检"
          :disabled="applying || reverting"
          @click="emit('close')"
        >
          <UiIcon name="close" size="sm" />
        </button>
      </div>

      <div class="modal-body">
        <div class="notice info">
          仅检查当前知识目录（
          <template v-for="(root, idx) in effectiveRoots" :key="root">
            <template v-if="idx > 0">、</template>
            <code class="mono">{{ root }}/</code>
          </template>
          <template v-if="effectiveRoots.length === 0">暂无知识目录</template>
          ）下的普通页面。只补齐具备唯一目录类型映射或合法公历 <code class="mono">YYYY-MM-DD</code> 文件名前缀的字段，不猜测页面类型、不采用文件修改时间。
        </div>

        <ErrorNotice v-if="loadError" :error="loadError" />
        <ErrorNotice v-if="applyError" :error="applyError" />

        <!-- VERSION_CONFLICT (External edit or config revision change -> whole batch zero writes) -->
        <div v-if="conflictMessage" class="notice error row-between" role="alert">
          <span style="flex:1 1 320px;">
            <strong>本次整批未写入任何文件：</strong>{{ conflictMessage }}
          </span>
          <button
            type="button"
            class="btn danger-outline xs"
            :disabled="loading"
            @click="runPreviewScan(false)"
          >重新扫描刷新</button>
        </div>

        <!-- Applied Success Feedback Card with One-Click Revert -->
        <div v-if="appliedRecord" class="cs-feedback-card" role="status">
          <div class="row-between">
            <strong>
              已完成补齐 · 整理记录 #{{ shortChangesetId(appliedRecord.changeset.id) }}
            </strong>
            <div class="row-flex">
              <span class="pill success">触发：原位元信息补齐</span>
              <button
                type="button"
                class="btn xs"
                :disabled="reverting"
                @click="handleRevertApplied"
              >
                <UiIcon name="undo" size="sm" />
                {{ reverting ? '正在撤销…' : '撤销此次补齐' }}
              </button>
            </div>
          </div>
          <span class="hint">
            已更新 {{ appliedRecord.updatedCount }} 篇页头，原有注释、编码与插件字段完整保留。
          </span>
        </div>

        <div v-if="loading && !preview" class="hint" style="padding:20px 4px;">
          正在只读检查知识目录页头元信息…
        </div>

        <template v-else-if="preview">
          <!-- Zero-Pending Empty State -->
          <div v-if="isZeroCandidatesOverall" class="meta-empty-state">
            <span style="color:var(--success);display:inline-flex;">
              <UiIcon name="check" size="lg" />
            </span>
            <strong style="font-size:15px;">当前知识目录没有可自动补齐的元信息</strong>
            <p class="hint" style="max-width:480px;">
              已检查当前全部知识目录的普通页面。
              <template v-if="preview.manualOnly.length > 0">
                有 {{ preview.manualOnly.length }} 篇页面缺少页面类型或日期，因无唯一规则映射，需人工按页补充。
              </template>
            </p>
            <div class="row-flex" style="margin-top:4px;">
              <button type="button" class="btn sm" :disabled="loading" @click="runPreviewScan(false)">
                <UiIcon name="refresh" size="sm" /> 重新扫描
              </button>
            </div>
          </div>

          <!-- Scope Filter & Bulk Selection Controls -->
          <div
            v-if="!isZeroCandidatesOverall || preview.manualOnly.length > 0 || preview.skipped.length > 0"
            class="row-between"
          >
            <div v-if="preview.wikiRoots.length > 0" class="segmented" style="flex:0 1 auto;">
              <button
                type="button"
                :class="{ active: activeScope === 'all' }"
                @click="activeScope = 'all'"
              >全部知识目录</button>
              <button
                v-for="root in preview.wikiRoots"
                :key="root"
                type="button"
                :class="{ active: activeScope === root }"
                @click="activeScope = root"
              >{{ root }}/</button>
            </div>
            <div class="row-flex">
              <button
                type="button"
                class="btn quiet xs"
                :disabled="loading"
                @click="runPreviewScan(false)"
              >
                <UiIcon name="refresh" size="sm" /> 重新扫描
              </button>
              <button
                v-if="!isZeroCandidatesOverall"
                type="button"
                class="btn quiet xs"
                :disabled="pendingCandidatesInScope.length === 0"
                @click="selectAllInScope"
              >全选当前范围</button>
              <button
                v-if="!isZeroCandidatesOverall"
                type="button"
                class="btn quiet xs"
                :disabled="pendingCandidatesInScope.length === 0"
                @click="clearAllInScope"
              >取消全选</button>
            </div>
          </div>

          <!-- Main Split: Left List + Right Sticky Diff -->
          <div
            v-if="!isZeroCandidatesOverall || manualOnlyInScope.length > 0 || skippedInScope.length > 0"
            class="meta-split"
          >
            <!-- Left Column: Pending Candidates, Manual-Only Notes & Collapsible Skipped -->
            <div class="meta-list-col">
              <template v-if="!isZeroCandidatesOverall">
                <template v-if="pendingCandidatesInScope.length > 0">
                  <div
                    v-for="page in pendingCandidatesInScope"
                    :key="page.path"
                    class="meta-item"
                    :class="{ selected: selectedPath === page.path }"
                    @click="selectedPath = page.path"
                  >
                    <div class="row-between">
                      <div class="row-flex" style="min-width:0;flex:1;">
                        <input
                          type="checkbox"
                          :checked="isPageChecked(page.path)"
                          :aria-label="`选择补齐 ${page.title}`"
                          style="accent-color:var(--accent);cursor:pointer;"
                          @click.stop
                          @change="togglePage(page, ($event.target as HTMLInputElement).checked)"
                        >
                        <strong style="font-size:12.5px;word-break:break-word;">{{ page.title }}</strong>
                        <span v-if="!page.hasFrontmatter" class="pill info">新建页头</span>
                      </div>
                      <span class="pill">{{ page.wikiRoot }}/</span>
                    </div>

                    <span class="mono hint" style="font-size:11px;word-break:break-all;">
                      {{ page.path }}
                    </span>

                    <div class="row-flex">
                      <label
                        v-for="s in page.suggestions"
                        :key="s.field"
                        class="meta-field-toggle"
                        :class="{ checked: isFieldChecked(page.path, s.field) }"
                        :title="s.reason"
                        @click.stop
                      >
                        <input
                          type="checkbox"
                          :checked="isFieldChecked(page.path, s.field)"
                          @change="toggleField(page, s.field, ($event.target as HTMLInputElement).checked)"
                        >
                        <span>+ {{ s.field }}: {{ s.value }}</span>
                      </label>
                    </div>

                    <span
                      v-for="(note, idx) in page.missingManualNotes"
                      :key="idx"
                      class="hint"
                      style="font-size:11.5px;"
                    >{{ note }}</span>
                  </div>
                </template>

                <div v-else class="notice success">
                  当前筛选范围内已无待补齐页面（已写入项可通过上方整理记录一键撤销）。
                </div>
              </template>

              <!-- Group 2: Manual-Only Reminder Pages -->
              <template v-if="manualOnlyInScope.length > 0">
                <div class="hint" style="font-weight:600;margin-top:4px;">
                  仅提醒缺项（无唯一规则，不自动补写）
                </div>
                <div
                  v-for="mp in manualOnlyInScope"
                  :key="mp.path"
                  class="meta-item readonly"
                  :class="{ selected: selectedPath === mp.path }"
                  @click="selectedPath = mp.path"
                >
                  <div class="row-between">
                    <strong style="font-size:12.5px;word-break:break-word;">{{ mp.title }}</strong>
                    <button
                      type="button"
                      class="btn quiet xs"
                      @click.stop="handleOpenManualPage(mp.path)"
                    >打开页面</button>
                  </div>
                  <span class="mono hint" style="font-size:11px;word-break:break-all;">{{ mp.path }}</span>
                  <span
                    v-for="(note, idx) in mp.notes"
                    :key="idx"
                    class="hint"
                    style="font-size:11.5px;"
                  >{{ note }}</span>
                </div>
              </template>

              <!-- Group 3: Collapsible Skipped Pages (Synced with Scope Filter) -->
              <div v-if="skippedInScope.length > 0" class="skip-accordion">
                <button
                  type="button"
                  class="skip-head"
                  :aria-expanded="skipExpanded"
                  @click="skipExpanded = !skipExpanded"
                >
                  <span class="row-flex">
                    <UiIcon :name="skipExpanded ? 'chevronDown' : 'chevronRight'" size="sm" />
                    <span>当前范围已安全跳过 {{ skippedInScope.length }} 篇特殊页面（点击展开原因）</span>
                  </span>
                  <span class="pill">保护机制</span>
                </button>
                <div v-if="skipExpanded" class="skip-body">
                  <div v-for="sk in skippedInScope" :key="sk.path" class="skip-row">
                    <div class="row-between">
                      <span class="mono" style="word-break:break-all;">{{ sk.path }}</span>
                      <span class="pill" :class="skippedMeta(sk).tone">{{ skippedMeta(sk).label }}</span>
                    </div>
                    <span class="hint">{{ sk.detail }}</span>
                  </div>
                </div>
              </div>
            </div>

            <!-- Right Column: Sticky Local Frontmatter Diff Preview -->
            <div class="meta-diff-col">
              <template v-if="activeCandidate && activeDiffPreview">
                <div class="fm-diff-box">
                  <div class="fm-diff-head">
                    <div class="row-between">
                      <strong style="font-size:13px;">局部页头差异预览：{{ activeCandidate.title }}</strong>
                      <span class="pill">
                        {{ activeCandidate.hasFrontmatter ? '仅补充页头字段' : '文件开头新建页头' }}
                      </span>
                    </div>
                    <span class="mono hint" style="font-size:11px;word-break:break-all;">
                      {{ activeCandidate.path }}
                    </span>
                    <div class="row-flex">
                      <span
                        v-for="badge in fidelityBadgesFor(activeCandidate)"
                        :key="badge"
                        class="pill success"
                      >{{ badge }}</span>
                    </div>
                  </div>

                  <div class="fm-diff-code">
                    <div
                      v-for="(ln, idx) in activeDiffPreview.diffLines"
                      :key="idx"
                      class="fm-diff-line"
                      :class="{ add: ln.kind === 'add', comment: ln.kind === 'comment' }"
                    >
                      <span class="fm-ln">{{ ln.lineNo }}</span>
                      <span class="fm-sign">{{ ln.kind === 'add' ? '+' : ' ' }}</span>
                      <span>{{ ln.text }}</span>
                    </div>
                  </div>
                </div>

                <div v-if="activeCandidate.missingManualNotes.length > 0" class="notice">
                  <strong>以下字段需手动补充：</strong>
                  <div
                    v-for="(note, idx) in activeCandidate.missingManualNotes"
                    :key="idx"
                    style="margin-top:3px;"
                  >{{ note }}</div>
                </div>

                <div
                  v-if="activeCandidate.hasFrontmatter && activeDiffPreview.bodyPreview"
                  class="notice"
                  style="font-size:11.5px;"
                >
                  <span class="hint">正文首段预览（完全不触碰）：</span>
                  <div style="margin-top:4px;white-space:pre-wrap;color:var(--text-secondary);">
                    {{ activeDiffPreview.bodyPreview }}
                  </div>
                </div>
              </template>

              <template v-else-if="activeManualPage">
                <div class="fm-diff-box">
                  <div class="fm-diff-head">
                    <div class="row-between">
                      <strong style="font-size:13px;">{{ activeManualPage.title }}</strong>
                      <span class="pill">只读提醒</span>
                    </div>
                    <span class="mono hint" style="font-size:11px;word-break:break-all;">
                      {{ activeManualPage.path }}
                    </span>
                    <div class="row-flex">
                      <span class="pill">仅人工按页补充，不会自动写入</span>
                    </div>
                  </div>
                  <div style="padding:12px 14px;display:flex;flex-direction:column;gap:8px;font-size:12px;">
                    <strong>以下字段需手动补充：</strong>
                    <div v-for="(note, idx) in activeManualPage.notes" :key="idx" class="hint">
                      {{ note }}
                    </div>
                    <div>
                      <button
                        type="button"
                        class="btn sm"
                        @click="handleOpenManualPage(activeManualPage.path)"
                      >打开页面手动补充</button>
                    </div>
                  </div>
                </div>
              </template>

              <div v-else class="notice">
                当前筛选范围内没有需要预览差异的页面。
              </div>
            </div>
          </div>
        </template>
      </div>

      <div class="hud-foot">
        <span class="hint">将作为常规整理记录写入，随时可在整理历史中按页撤销</span>
        <div class="row-flex">
          <button
            type="button"
            class="btn sm"
            :disabled="applying || reverting"
            @click="emit('close')"
          >{{ appliedRecord && totalRemainingPending === 0 ? '完成' : '取消' }}</button>
          <button
            type="button"
            class="btn primary sm"
            :disabled="checkedPendingInScope.length === 0 || applying || loading || reverting"
            @click="handleApply"
          >{{ applying ? '正在写入…' : `应用所选补齐（${checkedPendingInScope.length} 篇）` }}</button>
        </div>
      </div>
    </div>
  </div>
</template>
