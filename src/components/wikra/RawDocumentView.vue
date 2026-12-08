<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { UiError } from '../../api/errors'
import ErrorNotice from '../ErrorNotice.vue'
import MarkdownPreview from '../../MarkdownPreview.vue'
import MarkdownEditorPane from './MarkdownEditorPane.vue'
import UiIcon from '../../UiIcon.vue'
import type { DocumentDetail, DocWidthMode, WikilinkCandidate } from '../../m2'
import { shortDate } from '../../utils/wikra'

const props = defineProps<{
  session: string
  doc: DocumentDetail | null
  loading: boolean
  error: UiError | null
  editorMode: 'preview' | 'source'
  docWidth: DocWidthMode
  wikiTitleMap: Record<string, string>
  organizing: boolean
  promoting: boolean
  externalChanged: boolean
  wikilinkCandidates?: WikilinkCandidate[]
}>()

const emit = defineEmits<{
  'update:editorMode': [mode: 'preview' | 'source']
  toggleWidth: []
  openExternalUrl: [url: string]
  openWiki: [path: string]
  openWikilink: [target: string]
  reorganize: [path: string]
  promoteToWiki: [path: string]
  documentSaved: [doc: DocumentDetail]
  reloadDoc: [path: string]
  dismissExternal: []
  dirtyChange: [payload: { path: string; dirty: boolean; draft: string }]
}>()

const editorPaneRef = ref<InstanceType<typeof MarkdownEditorPane> | null>(null)
const hasOpenedEditor = ref(props.editorMode === 'source')

watch(
  () => props.editorMode,
  (mode) => {
    if (mode === 'source') hasOpenedEditor.value = true
  },
)

watch(
  () => props.doc?.path,
  () => {
    if (!hasOpenedEditor.value) {
      emit('dirtyChange', { path: props.doc?.path ?? '', dirty: false, draft: props.doc?.body ?? '' })
    }
  },
  { immediate: true },
)

const isFullWidth = computed(() => props.docWidth === 'full')

const rawEditWarning = computed(() => {
  if (!props.doc) return ''
  if (props.doc.linkedWikiPaths.length > 0) {
    return '提示：已有知识页引用了这份原文。如果你改动了被引用的原话，保存后可点击「重新整理」同步更新关联知识页。'
  }
  return ''
})

function wikiTitle(path: string): string {
  return props.wikiTitleMap[path] || path.split('/').pop()?.replace(/\.md$/i, '') || path
}

async function ensureSavedBeforeAction(): Promise<boolean> {
  if (!hasOpenedEditor.value || !editorPaneRef.value) return true
  const ok = await editorPaneRef.value.saveSource()
  if (!ok && props.editorMode !== 'source') {
    emit('update:editorMode', 'source')
  }
  return ok
}

async function triggerReorganize() {
  if (!props.doc || props.organizing) return
  if (!(await ensureSavedBeforeAction())) return
  emit('reorganize', props.doc.path)
}

async function triggerPromoteToWiki() {
  if (!props.doc || props.promoting || props.organizing) return
  if (!(await ensureSavedBeforeAction())) return
  emit('promoteToWiki', props.doc.path)
}

function reloadFromDisk() {
  if (!props.doc) return
  editorPaneRef.value?.resetToDoc()
  emit('dirtyChange', { path: props.doc.path, dirty: false, draft: props.doc.body })
  emit('reloadDoc', props.doc.path)
}

defineExpose({
  ensureSaved: ensureSavedBeforeAction,
})
</script>

<template>
  <div class="stage-body flush">
    <div v-if="loading && !doc" class="empty-stage">
      <p>正在读取原文…</p>
    </div>

    <div v-else-if="error && !doc" class="empty-stage">
      <ErrorNotice :error="error" />
    </div>

    <div v-else-if="!doc" class="empty-stage">
      <UiIcon name="file" size="lg" />
      <p>请选择一份原文进行阅读</p>
    </div>

    <template v-else>
      <div class="doc-toolbar">
        <div class="breadcrumb" :title="doc.path">{{ doc.path }}</div>
        <div class="doc-toolbar-actions">
          <button
            type="button"
            class="btn sm"
            :class="{ primary: editorMode === 'preview' }"
            title="阅读模式 (Ctrl+E)"
            @click="emit('update:editorMode', 'preview')"
          >阅读</button>
          <button
            type="button"
            class="btn sm"
            :class="{ primary: editorMode === 'source' }"
            title="编辑本地原文 (Ctrl+E)"
            @click="emit('update:editorMode', 'source')"
          >编辑</button>
          <button
            v-if="doc.sourceUrl"
            type="button"
            class="btn sm"
            @click="emit('openExternalUrl', doc.sourceUrl)"
          >
            <UiIcon name="external" size="sm" /> 打开原网页 ↗
          </button>
          <button
            type="button"
            class="btn quiet sm"
            :class="{ 'active-toggle': isFullWidth }"
            title="切换适读宽度或铺满整栏"
            @click="emit('toggleWidth')"
          >
            <UiIcon name="width" size="sm" />
            <span>{{ isFullWidth ? '适读宽' : '铺满宽' }}</span>
          </button>
          <button
            type="button"
            class="btn sm"
            :disabled="organizing || promoting"
            @click="triggerReorganize"
          >{{ organizing ? '正在整理…' : doc.linkedWikiPaths.length > 0 ? '重新整理' : '整理进知识库' }}</button>
          <button
            type="button"
            class="btn quiet sm"
            :disabled="promoting || organizing"
            title="跳过 AI 筛选，直接将当前原文存为一篇独立知识页"
            @click="triggerPromoteToWiki"
          >{{ promoting ? '保存中…' : '存为知识页' }}</button>
        </div>
      </div>

      <MarkdownEditorPane
        v-if="hasOpenedEditor"
        v-show="editorMode === 'source'"
        ref="editorPaneRef"
        :session="session"
        :doc="doc"
        editor-id="raw-source-editor"
        :external-changed="externalChanged"
        :wikilink-candidates="wikilinkCandidates"
        :warning-banner="rawEditWarning"
        placeholder-text="在此修改原始随手记或网页剪藏内容，Ctrl+S 保存到本地 Markdown 文件…"
        footer-note="你可以手动修改原文 · AI 整理绝不会改动原始文件"
        @document-saved="emit('documentSaved', $event)"
        @reload-doc="emit('reloadDoc', $event)"
        @dismiss-external="emit('dismissExternal')"
        @dirty-change="emit('dirtyChange', $event)"
        @wikilink="emit('openWikilink', $event)"
      />

      <div v-show="editorMode !== 'source'" class="doc-scroll">
        <article class="doc-paper">
          <div class="doc-title-row">
            <h1>{{ doc.title }}</h1>
            <span class="mono" style="font-size:11.5px;color:var(--muted);">
              {{ shortDate(doc.updatedAt) }}
            </span>
          </div>

          <div v-if="externalChanged" class="external-reload-bar" role="status">
            <span>检测到本地文件已在外部更新，是否重新加载最新内容？</span>
            <div style="display:flex;gap:6px;flex:none;">
              <button type="button" class="btn sm primary" @click="reloadFromDisk">重新加载</button>
              <button type="button" class="btn quiet sm" @click="emit('dismissExternal')">保留当前</button>
            </div>
          </div>

          <div class="raw-origin-banner">
            <div style="display:flex;flex-wrap:wrap;align-items:center;gap:8px;">
              <span class="pill accent">{{ doc.typeLabel || '原文' }} · 原始资料</span>
              <span v-if="doc.linkedWikiPaths.length > 0" style="color:var(--text-secondary);">
                已整理进知识页：
                <template v-for="(wp, i) in doc.linkedWikiPaths" :key="wp">
                  <span v-if="i > 0"> · </span>
                  <button type="button" class="wikilink" @click="emit('openWiki', wp)">
                    [[{{ wikiTitle(wp) }}]]
                  </button>
                </template>
              </span>
              <span v-else style="color:var(--muted);">尚未整理进知识页</span>
            </div>
            <span style="font-size:11.5px;color:var(--muted);">你可以随时手动编辑此原文；AI 整理绝不会自动改动原始内容</span>
          </div>

          <div class="prose">
            <MarkdownPreview
              :source="doc.body"
              :session="session"
              :base-path="doc.path"
              hide-frontmatter
              @wikilink="emit('openWikilink', $event)"
            />
          </div>
        </article>
      </div>
    </template>
  </div>
</template>
