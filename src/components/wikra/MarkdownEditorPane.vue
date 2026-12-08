<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { api } from '../../api/client'
import { parseAppError, type UiError } from '../../api/errors'
import CaptureEditor from '../../CaptureEditor.vue'
import type { MarkdownFormatAction } from '../../editor/markdownFormat'
import ErrorNotice from '../ErrorNotice.vue'
import MarkdownPreview from '../../MarkdownPreview.vue'
import UiIcon from '../../UiIcon.vue'
import type { DocCitation, DocumentDetail, WikilinkCandidate } from '../../m2'
import { shortDate } from '../../utils/wikra'

const props = withDefaults(
  defineProps<{
    session: string
    doc: DocumentDetail
    editorId?: string
    externalChanged?: boolean
    wikilinkCandidates?: WikilinkCandidate[]
    placeholderText?: string
    warningBanner?: string
    footerNote?: string
  }>(),
  {
    editorId: 'markdown-source-editor',
    externalChanged: false,
    wikilinkCandidates: () => [],
    placeholderText: '在此编辑 Markdown 文档，输入 [[ 或 【【 可自动补全关联知识页…',
    warningBanner: '',
    footerNote: '100% 兼容 Obsidian 格式',
  },
)

const emit = defineEmits<{
  documentSaved: [doc: DocumentDetail]
  reloadDoc: [path: string]
  dismissExternal: []
  dirtyChange: [payload: { path: string; dirty: boolean; draft: string }]
  openEvidence: [citation: DocCitation]
  docCiteHover: [citation: DocCitation, el: HTMLElement, immediate: boolean]
  docCiteLeave: []
  wikilink: [target: string, event?: MouseEvent]
}>()

const sourceEditorRef = ref<InstanceType<typeof CaptureEditor> | null>(null)
const splitPreview = ref(false)
const sourceDraft = ref('')
const draftBaseHash = ref('')
const dirty = ref(false)
const saving = ref(false)
const saveError = ref<UiError | null>(null)
const versionConflict = ref(false)

const sourceStats = computed(() => {
  const text = sourceDraft.value
  const chars = text.replace(/\s+/g, '').length
  const lines = text.length === 0 ? 0 : text.split(/\r\n?|\n/).length
  return { chars, lines }
})

function resetToDoc() {
  saveError.value = null
  versionConflict.value = false
  sourceDraft.value = props.doc.body
  draftBaseHash.value = props.doc.contentHash
  dirty.value = false
  emit('dirtyChange', { path: props.doc.path, dirty: false, draft: sourceDraft.value })
}

watch(
  () => props.doc.path,
  () => {
    resetToDoc()
  },
  { immediate: true },
)

watch(
  () => props.doc.contentHash,
  () => {
    if (!dirty.value && !saving.value) {
      sourceDraft.value = props.doc.body
      draftBaseHash.value = props.doc.contentHash
      versionConflict.value = false
      emit('dirtyChange', { path: props.doc.path, dirty: false, draft: sourceDraft.value })
    }
  },
)

function applyFormat(action: MarkdownFormatAction) {
  sourceEditorRef.value?.runFormat(action)
}

function onSourceUpdate(val: string) {
  sourceDraft.value = val
  dirty.value = val !== props.doc.body
  emit('dirtyChange', { path: props.doc.path, dirty: dirty.value, draft: val })
  if (saveError.value) saveError.value = null
}

async function saveSource(): Promise<boolean> {
  const current = props.doc
  if (saving.value) return false
  if (!dirty.value) return true
  const submittedPath = current.path
  const submittedBody = sourceDraft.value
  const expectedHash = draftBaseHash.value || current.contentHash
  saving.value = true
  saveError.value = null
  versionConflict.value = false
  try {
    const updated = await api.saveMarkdownDocument(
      props.session,
      submittedPath,
      expectedHash,
      submittedBody,
    )
    if (props.doc.path === submittedPath) {
      draftBaseHash.value = updated.contentHash
      if (sourceDraft.value === submittedBody) {
        dirty.value = false
        sourceDraft.value = updated.body
        emit('dirtyChange', { path: updated.path, dirty: false, draft: updated.body })
      } else {
        dirty.value = sourceDraft.value !== updated.body
        emit('dirtyChange', { path: updated.path, dirty: dirty.value, draft: sourceDraft.value })
      }
    }
    emit('documentSaved', updated)
    return sourceDraft.value === updated.body
  } catch (err) {
    const parsed = parseAppError(err)
    if (parsed.code === 'VERSION_CONFLICT') {
      versionConflict.value = true
    } else {
      saveError.value = parsed
    }
    return false
  } finally {
    saving.value = false
  }
}

function discardSource() {
  resetToDoc()
}

function reloadFromDisk() {
  resetToDoc()
  emit('reloadDoc', props.doc.path)
}

function handleSourceKeydown(e: KeyboardEvent) {
  if (e.isComposing || e.keyCode === 229) return
  if (e.ctrlKey && e.key.toLowerCase() === 's') {
    e.preventDefault()
    void saveSource()
  }
}

defineExpose({
  getDraft: () => sourceDraft.value,
  saveSource,
  resetToDoc,
})
</script>

<template>
  <div class="source-workspace" @keydown="handleSourceKeydown">
    <div v-if="versionConflict || externalChanged || saveError || warningBanner" class="source-alerts">
      <div v-if="versionConflict || externalChanged" class="external-reload-bar" role="status">
        <span>
          {{ versionConflict
            ? '本地文件已被外部（如 Obsidian）或后台整理修改，当前保存未覆盖磁盘文件。是否重新加载最新内容？'
            : '检测到本地文件已在外部更新，是否重新加载最新内容？' }}
        </span>
        <div style="display:flex;gap:6px;flex:none;">
          <button type="button" class="btn sm primary" @click="reloadFromDisk">重新加载</button>
          <button
            type="button"
            class="btn quiet sm"
            @click="versionConflict = false; emit('dismissExternal')"
          >保留当前</button>
        </div>
      </div>
      <div v-if="warningBanner" class="source-warn-banner" role="note">
        <span>{{ warningBanner }}</span>
      </div>
      <ErrorNotice v-if="saveError" :error="saveError" />
    </div>

    <div class="md-toolbar" role="toolbar" aria-label="Markdown 编辑工具栏">
      <div class="md-toolbar-left">
        <div class="md-tb-group">
          <button type="button" class="md-tb-btn" title="撤销 (Ctrl+Z)" @mousedown.prevent @click="applyFormat('undo')">
            <UiIcon name="undo" size="sm" />
          </button>
          <button type="button" class="md-tb-btn" title="重做 (Ctrl+Y)" @mousedown.prevent @click="applyFormat('redo')">
            <svg class="ui-icon sm" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <path d="M15 14l5-5-5-5M20 9H9.5a5.5 5.5 0 0 0 0 11H13" />
            </svg>
          </button>
        </div>

        <span class="md-tb-sep" aria-hidden="true" />

        <div class="md-tb-group">
          <button type="button" class="md-tb-btn mono" title="一级标题 (# )" @mousedown.prevent @click="applyFormat('h1')">H1</button>
          <button type="button" class="md-tb-btn mono" title="二级标题 (## )" @mousedown.prevent @click="applyFormat('h2')">H2</button>
          <button type="button" class="md-tb-btn mono" title="三级标题 (### )" @mousedown.prevent @click="applyFormat('h3')">H3</button>
        </div>

        <span class="md-tb-sep" aria-hidden="true" />

        <div class="md-tb-group">
          <button type="button" class="md-tb-btn" style="font-weight:700;" title="粗体 (Ctrl+B)" @mousedown.prevent @click="applyFormat('bold')">B</button>
          <button type="button" class="md-tb-btn" style="font-style:italic;font-family:Georgia,serif;" title="斜体 (Ctrl+I)" @mousedown.prevent @click="applyFormat('italic')">I</button>
          <button type="button" class="md-tb-btn" style="text-decoration:line-through;" title="删除线 (Ctrl+Shift+X)" @mousedown.prevent @click="applyFormat('strike')">S</button>
          <button type="button" class="md-tb-btn mono" title="行内代码 (`code`)" @mousedown.prevent @click="applyFormat('code')">&lt;/&gt;</button>
        </div>

        <span class="md-tb-sep" aria-hidden="true" />

        <div class="md-tb-group">
          <button type="button" class="md-tb-btn" title="无序列表 (- )" @mousedown.prevent @click="applyFormat('ul')">• 列表</button>
          <button type="button" class="md-tb-btn" title="有序列表 (1. )" @mousedown.prevent @click="applyFormat('ol')">1. 编号</button>
          <button type="button" class="md-tb-btn" title="待办清单 (- [ ] )" @mousedown.prevent @click="applyFormat('task')">☑ 待办</button>
          <button type="button" class="md-tb-btn" title="引用块 (> )" @mousedown.prevent @click="applyFormat('quote')">引用</button>
          <button type="button" class="md-tb-btn" title="代码块 (```)" @mousedown.prevent @click="applyFormat('codeblock')">代码块</button>
          <button type="button" class="md-tb-btn" title="分割线 (---)" @mousedown.prevent @click="applyFormat('hr')">分割线</button>
        </div>

        <span class="md-tb-sep" aria-hidden="true" />

        <div class="md-tb-group">
          <button type="button" class="md-tb-btn" title="插入链接 ([文字](url))" @mousedown.prevent @click="applyFormat('link')">
            <UiIcon name="link" size="sm" />
            <span>链接</span>
          </button>
          <button type="button" class="md-tb-btn accent" title="插入知识页双链并自动补全 ([[)" @mousedown.prevent @click="applyFormat('wikilink')">[[ 双链</button>
          <button type="button" class="md-tb-btn" title="插入 Markdown 表格" @mousedown.prevent @click="applyFormat('table')">表格</button>
        </div>
      </div>

      <div class="md-toolbar-right">
        <button
          type="button"
          class="btn quiet sm"
          :class="{ 'active-toggle': splitPreview }"
          title="左右分屏实时预览渲染效果"
          @click="splitPreview = !splitPreview"
        >
          <UiIcon name="split" size="sm" />
          <span>实时预览</span>
        </button>
        <button
          v-if="dirty"
          type="button"
          class="btn quiet sm"
          :disabled="saving"
          @click="discardSource"
        >放弃</button>
        <button
          type="button"
          class="btn sm"
          :class="dirty ? 'primary' : 'quiet'"
          :disabled="!dirty || saving"
          title="保存改动到本地 Markdown 文件 (Ctrl+S)"
          @click="saveSource"
        >{{ saving ? '保存中…' : dirty ? '保存改动' : '已保存' }}</button>
      </div>
    </div>

    <div class="source-panes" :class="{ 'is-split': splitPreview }">
      <div class="source-editor-pane">
        <CaptureEditor
          ref="sourceEditorRef"
          :model-value="sourceDraft"
          :editor-id="editorId"
          full-canvas
          :wikilink-candidates="wikilinkCandidates"
          :placeholder-text="placeholderText"
          @update:model-value="onSourceUpdate"
        />
      </div>

      <div v-if="splitPreview" class="source-preview-pane" aria-label="实时预览">
        <article class="prose source-preview-prose">
          <MarkdownPreview
            :source="sourceDraft"
            :session="session"
            :base-path="doc.path"
            hide-frontmatter
            :doc-citations="doc.citations"
            @doc-cite="emit('openEvidence', $event)"
            @doc-cite-hover="(c, el, imm) => emit('docCiteHover', c, el, imm)"
            @doc-cite-leave="emit('docCiteLeave')"
            @wikilink="(t, e) => emit('wikilink', t, e)"
          />
        </article>
      </div>
    </div>

    <div class="source-footer">
      <div class="source-footer-left">
        <span class="source-footer-title" :title="doc.title">{{ doc.title }}</span>
        <span class="source-footer-sep">·</span>
        <span>更新于 {{ shortDate(doc.updatedAt) }}</span>
        <span class="source-footer-sep">·</span>
        <span>{{ footerNote }}</span>
      </div>
      <div class="source-footer-right mono">
        <span>{{ sourceStats.chars }} 字 · {{ sourceStats.lines }} 行</span>
        <span class="source-sync-pill" :class="{ dirty }">
          <span class="source-sync-dot" />
          {{ dirty ? '未保存 (Ctrl+S)' : '已同步' }}
        </span>
      </div>
    </div>
  </div>
</template>
