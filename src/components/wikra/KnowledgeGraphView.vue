<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import type { UiError } from '../../api/errors'
import type { GraphGap, KnowledgeGraph, VaultZone } from '../../m2'
import UiIcon from '../../UiIcon.vue'
import { computeGraphLayout, type PositionedGraphNode } from '../../utils/graphLayout'
import ErrorNotice from '../ErrorNotice.vue'

const props = defineProps<{
  graph: KnowledgeGraph | null
  loading: boolean
  error: UiError | null
  includeMetaPages: boolean
}>()

const emit = defineEmits<{
  'update:includeMetaPages': [val: boolean]
  openWiki: [path: string]
  dismissGap: [gapId: string]
  askGap: [gap: GraphGap]
}>()

const typeFilter = ref<string>('all')
const searchQuery = ref('')
const selectedNodeId = ref('')
const selectedEdgeId = ref('')
const hoveredNodeId = ref('')
const focusedByClick = ref(false)
const userToggledCrossZone = ref<boolean | null>(null)
const userToggledOrphans = ref<boolean | null>(null)

const stageEl = ref<HTMLElement>()
const svgEl = ref<SVGSVGElement>()
const stageW = ref(760)
const stageH = ref(440)
const zoom = ref(1)
const panX = ref(380)
const panY = ref(200)
const isPanning = ref(false)

let resizeObserver: ResizeObserver | undefined
let hasAutoFittedOnce = false
let activePointerId: number | null = null
let dragStartX = 0
let dragStartY = 0
let panStartX = 0
let panStartY = 0
let didPanDrag = false

const filters = [
  { id: 'all', label: '全部' },
  { id: 'decision', label: '决策' },
  { id: 'concept', label: '概念' },
  { id: 'synthesis', label: '综论' },
  { id: 'entity', label: '组件' },
]

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, value))
}

const allNodes = computed(() => props.graph?.nodes || [])
const hasWikiNodes = computed(() => allNodes.value.some((n) => n.zone === 'wiki'))

const typeMatchedNodes = computed(() => {
  if (typeFilter.value === 'all') return allNodes.value
  return allNodes.value.filter((n) => n.docType === typeFilter.value)
})

const crossZoneCount = computed(() =>
  hasWikiNodes.value ? typeMatchedNodes.value.filter((n) => n.zone !== 'wiki').length : 0,
)

const showCrossZone = computed(() => {
  if (!hasWikiNodes.value || crossZoneCount.value === 0) return false
  if (userToggledCrossZone.value !== null) return userToggledCrossZone.value
  return crossZoneCount.value <= 24
})

const zoneScopedNodes = computed(() => {
  if (!hasWikiNodes.value || showCrossZone.value) return typeMatchedNodes.value
  return typeMatchedNodes.value.filter((n) => n.zone === 'wiki')
})

const orphanCountInScope = computed(
  () => zoneScopedNodes.value.filter((n) => n.isOrphan).length,
)

const connectedCountInScope = computed(
  () => zoneScopedNodes.value.length - orphanCountInScope.value,
)

const showOrphans = computed(() => {
  if (orphanCountInScope.value === 0) return false
  if (userToggledOrphans.value !== null) return userToggledOrphans.value
  return orphanCountInScope.value <= 12 || connectedCountInScope.value === 0
})

const scopedNodes = computed(() => {
  if (showOrphans.value) return zoneScopedNodes.value
  return zoneScopedNodes.value.filter((n) => !n.isOrphan)
})

const scopedNodeIds = computed(() => new Set(scopedNodes.value.map((n) => n.id)))

const filteredEdges = computed(() => {
  const edges = props.graph?.edges || []
  const ids = scopedNodeIds.value
  return edges.filter((e) => e.from !== e.to && ids.has(e.from) && ids.has(e.to))
})

const positionedNodes = computed<PositionedGraphNode[]>(() =>
  computeGraphLayout(scopedNodes.value, filteredEdges.value),
)

const nodeById = computed(() => {
  const map = new Map<string, PositionedGraphNode>()
  for (const n of positionedNodes.value) map.set(n.id, n)
  return map
})

const topDegreeIds = computed(() => {
  const sorted = [...positionedNodes.value]
    .filter((n) => n.viewDegree > 0)
    .sort((a, b) => b.viewDegree - a.viewDegree || a.id.localeCompare(b.id))
  return new Set(sorted.slice(0, 12).map((n) => n.id))
})

watch(
  () => [positionedNodes.value, filteredEdges.value] as const,
  ([nodes, edges]) => {
    if (!nodes.some((n) => n.id === selectedNodeId.value)) {
      selectedNodeId.value = nodes[0]?.id || ''
      focusedByClick.value = false
    }
    if (hoveredNodeId.value && !nodes.some((n) => n.id === hoveredNodeId.value)) {
      hoveredNodeId.value = ''
    }
    if (!edges.some((e) => e.id === selectedEdgeId.value)) {
      selectedEdgeId.value = edges[0]?.id || ''
    }
  },
  { immediate: true },
)

const activeNode = computed(
  () => nodeById.value.get(selectedNodeId.value) || positionedNodes.value[0] || null,
)
const activeEdge = computed(
  () =>
    filteredEdges.value.find((e) => e.id === selectedEdgeId.value)
    || filteredEdges.value[0]
    || null,
)
const activeNodeEdges = computed(() => {
  if (!activeNode.value) return filteredEdges.value
  const id = activeNode.value.id
  return filteredEdges.value.filter((e) => e.from === id || e.to === id)
})

const focusNodeId = computed(() => {
  if (hoveredNodeId.value && nodeById.value.has(hoveredNodeId.value)) {
    return hoveredNodeId.value
  }
  if (focusedByClick.value && selectedNodeId.value && nodeById.value.has(selectedNodeId.value)) {
    return selectedNodeId.value
  }
  return ''
})

const spotlightNeighborIds = computed(() => {
  const fid = focusNodeId.value
  const set = new Set<string>()
  if (!fid) return set
  set.add(fid)
  for (const e of filteredEdges.value) {
    if (e.from === fid) set.add(e.to)
    else if (e.to === fid) set.add(e.from)
  }
  return set
})

const normalizedSearch = computed(() => searchQuery.value.trim().toLowerCase())

function matchesSearch(node: PositionedGraphNode): boolean {
  const q = normalizedSearch.value
  if (!q) return false
  return node.title.toLowerCase().includes(q) || node.id.toLowerCase().includes(q)
}

const searchMatches = computed(() => {
  if (!normalizedSearch.value) return []
  return positionedNodes.value.filter((n) => matchesSearch(n))
})

const orderedRenderNodes = computed(() => {
  const fid = focusNodeId.value
  const neighbors = spotlightNeighborIds.value
  const activeId = activeNode.value?.id || ''
  const hoverId = hoveredNodeId.value

  const rank = (n: PositionedGraphNode) => {
    if (n.id === hoverId || n.id === activeId) return 4
    if (fid && neighbors.has(n.id)) return 3
    if (normalizedSearch.value && matchesSearch(n)) return 3
    if (n.isHub) return 2
    if (n.viewDegree > 0) return 1
    return 0
  }

  return [...positionedNodes.value].sort((a, b) => rank(a) - rank(b))
})

const labelFontSize = computed(
  () => Math.round(Math.max(9.5, Math.min(13, 11.5 / Math.pow(zoom.value, 0.35))) * 10) / 10,
)

const zoomPercent = computed(() => Math.round(zoom.value * 100))

function nodeRadius(n: PositionedGraphNode): number {
  if (hasWikiNodes.value && n.zone !== 'wiki') return 6.5
  if (n.isHub) return 11
  if (n.isOrphan) return 7.5
  return 8.5
}

function isCrossZoneNode(n: PositionedGraphNode): boolean {
  return hasWikiNodes.value && n.zone !== 'wiki'
}

function nodeFill(n: PositionedGraphNode): string {
  if (activeNode.value?.id === n.id) return 'var(--accent)'
  if (isCrossZoneNode(n)) return 'var(--surface)'
  if (n.isOrphan) return 'var(--warning)'
  return 'var(--surface-raised)'
}

function nodeStroke(n: PositionedGraphNode): string {
  if (activeNode.value?.id === n.id || n.isHub) return 'var(--accent)'
  if (isCrossZoneNode(n)) return n.zone === 'raw' ? 'var(--info)' : 'var(--muted)'
  return 'var(--line-strong)'
}

function nodeOpacity(n: PositionedGraphNode): number {
  if (focusNodeId.value) {
    return spotlightNeighborIds.value.has(n.id) ? 1 : 0.14
  }
  if (normalizedSearch.value) {
    return matchesSearch(n) ? 1 : 0.16
  }
  if (n.isOrphan && connectedCountInScope.value > 0) {
    return 0.85
  }
  return 1
}

function edgeOpacity(e: { id: string; from: string; to: string }): number {
  const isSelected = activeEdge.value?.id === e.id
  const fid = focusNodeId.value
  if (fid) {
    if (e.from === fid || e.to === fid) return isSelected ? 1 : 0.92
    return 0.08
  }
  return isSelected ? 1 : 0.52
}

function edgeWidth(e: { id: string; from: string; to: string }): number {
  const isSelected = activeEdge.value?.id === e.id
  const fid = focusNodeId.value
  if (fid && (e.from === fid || e.to === fid)) {
    return isSelected ? 2.8 : 2.1
  }
  return isSelected ? 2.5 : 1.4
}

function shouldShowLabel(n: PositionedGraphNode): boolean {
  if (n.id === activeNode.value?.id || n.id === hoveredNodeId.value) return true
  if (focusNodeId.value && spotlightNeighborIds.value.has(n.id)) return true
  if (normalizedSearch.value && matchesSearch(n)) return true
  if (positionedNodes.value.length <= 26) return true
  if (n.isHub || topDegreeIds.value.has(n.id)) return zoom.value >= 0.48
  if (n.viewDegree > 0 && n.zone === 'wiki') return zoom.value >= 1.05
  return zoom.value >= 1.45
}

function formatNodeLabel(n: PositionedGraphNode): string {
  const maxLen = n.id === activeNode.value?.id || n.id === hoveredNodeId.value ? 24 : 14
  return n.title.length > maxLen ? `${n.title.slice(0, maxLen)}…` : n.title
}

function zonePillInfo(zone: VaultZone): { label: string; cls: string } | null {
  if (!hasWikiNodes.value) return null
  if (zone === 'raw') return { label: '原文引用', cls: 'info' }
  if (zone === 'human') return { label: '人工关联', cls: '' }
  return { label: '知识页', cls: 'accent' }
}

function nodeTitle(id: string): string {
  return nodeById.value.get(id)?.title || id.split('/').pop()?.replace(/\.md$/i, '') || id
}

function edgeColor(kind: 'link' | 'citation'): string {
  return kind === 'citation' ? 'var(--info)' : 'var(--accent)'
}

function fitToViewport() {
  const nodes = positionedNodes.value
  if (!nodes.length || stageW.value <= 0 || stageH.value <= 0) return

  let minX = Infinity
  let maxX = -Infinity
  let minY = Infinity
  let maxY = -Infinity
  for (const n of nodes) {
    if (n.x < minX) minX = n.x
    if (n.x > maxX) maxX = n.x
    if (n.y < minY) minY = n.y
    if (n.y > maxY) maxY = n.y
  }

  const usableW = Math.max(180, stageW.value - 96)
  const usableH = Math.max(150, stageH.value - 124)
  const boxW = Math.max(160, maxX - minX + 48)
  const boxH = Math.max(120, maxY - minY + 48)
  const nextZoom = clamp(Math.min(usableW / boxW, usableH / boxH), 0.32, 1.3)
  const cx = (minX + maxX) / 2
  const cy = (minY + maxY) / 2

  zoom.value = nextZoom
  panX.value = stageW.value / 2 - cx * nextZoom
  panY.value = (stageH.value - 36) / 2 - cy * nextZoom
  hasAutoFittedOnce = true
}

function centerOnNode(node: PositionedGraphNode) {
  const targetZoom = clamp(Math.max(zoom.value, 1.05), 0.25, 3.5)
  zoom.value = targetZoom
  panX.value = stageW.value / 2 - node.x * targetZoom
  panY.value = (stageH.value - 36) / 2 - node.y * targetZoom
}

function applyZoomAtPoint(nextZoomRaw: number, sx: number, sy: number) {
  const nextZoom = clamp(nextZoomRaw, 0.25, 3.5)
  const ratio = nextZoom / zoom.value
  panX.value = sx - (sx - panX.value) * ratio
  panY.value = sy - (sy - panY.value) * ratio
  zoom.value = nextZoom
}

function stepZoom(factor: number) {
  applyZoomAtPoint(zoom.value * factor, stageW.value / 2, (stageH.value - 36) / 2)
}

function handleWheel(event: WheelEvent) {
  const rect = svgEl.value?.getBoundingClientRect()
  if (!rect) return
  const sx = event.clientX - rect.left
  const sy = event.clientY - rect.top
  const factor = Math.exp(-event.deltaY * 0.0012)
  applyZoomAtPoint(zoom.value * factor, sx, sy)
}

function handleSvgPointerDown(event: PointerEvent) {
  if (event.button !== 0) return
  if ((event.target as Element | null)?.closest('.graph-node')) return
  activePointerId = event.pointerId
  dragStartX = event.clientX
  dragStartY = event.clientY
  panStartX = panX.value
  panStartY = panY.value
  didPanDrag = false
}

function handleSvgPointerMove(event: PointerEvent) {
  if (activePointerId !== event.pointerId) return
  const dx = event.clientX - dragStartX
  const dy = event.clientY - dragStartY
  if (!didPanDrag && Math.hypot(dx, dy) > 4) {
    didPanDrag = true
    isPanning.value = true
    try {
      svgEl.value?.setPointerCapture(event.pointerId)
    } catch {
      // Ignore synthetic/unsupported pointer capture errors.
    }
  }
  if (didPanDrag) {
    panX.value = panStartX + dx
    panY.value = panStartY + dy
  }
}

function handleSvgPointerUp(event: PointerEvent) {
  if (activePointerId !== event.pointerId) return
  const dragged = didPanDrag
  activePointerId = null
  didPanDrag = false
  isPanning.value = false
  try {
    if (svgEl.value?.hasPointerCapture(event.pointerId)) {
      svgEl.value.releasePointerCapture(event.pointerId)
    }
  } catch {
    // Ignore pointer release errors.
  }
  if (!dragged && !(event.target as Element | null)?.closest('.graph-node, .graph-edge')) {
    focusedByClick.value = false
  }
}

function handleNodeClick(node: PositionedGraphNode) {
  selectedNodeId.value = node.id
  focusedByClick.value = true
  const touchesActive =
    activeEdge.value && (activeEdge.value.from === node.id || activeEdge.value.to === node.id)
  if (!touchesActive) {
    const first = filteredEdges.value.find((e) => e.from === node.id || e.to === node.id)
    if (first) selectedEdgeId.value = first.id
  }
}

function focusSearchFirstMatch() {
  const first = searchMatches.value[0]
  if (!first) return
  handleNodeClick(first)
  centerOnNode(first)
}

function toggleCrossZone() {
  userToggledCrossZone.value = !showCrossZone.value
}

function toggleOrphans() {
  userToggledOrphans.value = !showOrphans.value
}

const layoutSignature = computed(() => positionedNodes.value.map((n) => n.id).join('\0'))

watch(
  layoutSignature,
  async () => {
    await nextTick()
    if (positionedNodes.value.length > 0 && stageW.value > 0 && stageH.value > 0) {
      fitToViewport()
    }
  },
  { immediate: true },
)

function updateStageSize() {
  const el = stageEl.value
  if (!el) return
  const rect = el.getBoundingClientRect()
  if (rect.width > 0 && rect.height > 0) {
    const wasEmpty = !hasAutoFittedOnce
    stageW.value = rect.width
    stageH.value = rect.height
    if (wasEmpty && positionedNodes.value.length > 0) {
      fitToViewport()
    }
  }
}

onMounted(() => {
  updateStageSize()
  if (typeof ResizeObserver !== 'undefined' && stageEl.value) {
    resizeObserver = new ResizeObserver(() => {
      updateStageSize()
    })
    resizeObserver.observe(stageEl.value)
  }
})

onBeforeUnmount(() => {
  resizeObserver?.disconnect()
  resizeObserver = undefined
})
</script>

<template>
  <div class="stage-body flush">
    <div class="graph-layout">
      <div class="graph-canvas-wrap">
        <div class="graph-toolbar">
          <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap;">
            <span class="kicker">筛选</span>
            <button
              v-for="f in filters"
              :key="f.id"
              type="button"
              class="btn sm"
              :class="typeFilter === f.id ? 'primary' : 'quiet'"
              @click="typeFilter = f.id"
            >{{ f.label }}</button>

            <label class="graph-search-box" aria-label="在图谱中定位节点">
              <UiIcon name="search" size="sm" />
              <input
                v-model="searchQuery"
                type="text"
                placeholder="定位节点…"
                spellcheck="false"
                @keydown.enter.prevent="focusSearchFirstMatch"
                @keydown.esc.stop="searchQuery = ''"
              >
              <button
                v-if="searchQuery"
                type="button"
                class="graph-search-clear"
                aria-label="清空图谱搜索"
                @click="searchQuery = ''"
              >
                <UiIcon name="close" size="sm" />
              </button>
            </label>
          </div>

          <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap;font-size:11.5px;color:var(--muted);">
            <button
              v-if="hasWikiNodes && crossZoneCount > 0"
              type="button"
              class="btn xs"
              :class="showCrossZone ? 'active-toggle' : 'quiet'"
              title="切换是否显示与知识页存在双链/引文的跨区原文或人工页"
              @click="toggleCrossZone"
            >跨区关联 ({{ crossZoneCount }})</button>

            <button
              v-if="orphanCountInScope > 0"
              type="button"
              class="btn xs"
              :class="showOrphans ? 'active-toggle' : 'quiet'"
              title="切换是否显示当前无连接线的孤立知识页"
              @click="toggleOrphans"
            >孤立页 ({{ orphanCountInScope }})</button>

            <button
              type="button"
              class="btn xs"
              :class="includeMetaPages ? 'active-toggle' : 'quiet'"
              :title="includeMetaPages ? '点击隐藏目录与日志页' : '点击显示目录与日志页'"
              @click="emit('update:includeMetaPages', !includeMetaPages)"
            >{{ includeMetaPages ? '已显示目录与日志页' : '目录与日志页' }}</button>
          </div>
        </div>

        <div ref="stageEl" class="graph-svg-stage">
          <div v-if="loading && !graph" class="empty-stage">
            <p>正在构建知识图谱…</p>
          </div>
          <div v-else-if="error && !graph" class="empty-stage">
            <ErrorNotice :error="error" />
          </div>
          <div v-else-if="!positionedNodes.length" class="empty-stage">
            <p>当前筛选条件下暂无可展示的知识节点。</p>
            <button
              v-if="orphanCountInScope > 0 && !showOrphans"
              type="button"
              class="btn sm"
              style="margin-top:8px;"
              @click="userToggledOrphans = true"
            >显示 {{ orphanCountInScope }} 篇孤立页</button>
          </div>
          <template v-else>
            <svg
              ref="svgEl"
              class="graph-svg"
              :class="{ 'is-panning': isPanning }"
              role="img"
              aria-label="交互式知识图谱"
              @wheel.prevent="handleWheel"
              @pointerdown="handleSvgPointerDown"
              @pointermove="handleSvgPointerMove"
              @pointerup="handleSvgPointerUp"
              @pointercancel="handleSvgPointerUp"
            >
              <g :transform="`translate(${panX}, ${panY}) scale(${zoom})`">
                <g
                  v-for="e in filteredEdges"
                  :key="e.id"
                  class="graph-edge"
                  @click.stop="selectedEdgeId = e.id"
                >
                  <line
                    :x1="nodeById.get(e.from)?.x"
                    :y1="nodeById.get(e.from)?.y"
                    :x2="nodeById.get(e.to)?.x"
                    :y2="nodeById.get(e.to)?.y"
                    stroke="transparent"
                    :stroke-width="14 / Math.min(1, zoom)"
                  />
                  <line
                    :x1="nodeById.get(e.from)?.x"
                    :y1="nodeById.get(e.from)?.y"
                    :x2="nodeById.get(e.to)?.x"
                    :y2="nodeById.get(e.to)?.y"
                    :stroke="edgeColor(e.kind)"
                    :stroke-width="edgeWidth(e)"
                    :stroke-opacity="edgeOpacity(e)"
                    :stroke-dasharray="e.kind === 'citation' ? '3 3' : undefined"
                  />
                </g>

                <g
                  v-for="n in orderedRenderNodes"
                  :key="n.id"
                  class="graph-node"
                  :style="{ opacity: nodeOpacity(n) }"
                  @pointerenter="hoveredNodeId = n.id"
                  @pointerleave="hoveredNodeId = hoveredNodeId === n.id ? '' : hoveredNodeId"
                  @click.stop="handleNodeClick(n)"
                  @dblclick.stop="emit('openWiki', n.id)"
                >
                  <circle
                    :cx="n.x"
                    :cy="n.y"
                    :r="nodeRadius(n) + (activeNode?.id === n.id || (normalizedSearch && matchesSearch(n)) ? 4.5 : 0)"
                    :fill="activeNode?.id === n.id || (normalizedSearch && matchesSearch(n)) ? 'var(--accent-soft)' : 'transparent'"
                  />
                  <circle
                    :cx="n.x"
                    :cy="n.y"
                    :r="nodeRadius(n)"
                    :fill="nodeFill(n)"
                    :stroke="nodeStroke(n)"
                    :stroke-width="n.isHub || activeNode?.id === n.id ? 2 : 1.7"
                    :stroke-dasharray="isCrossZoneNode(n) ? '2.5 2' : undefined"
                  />
                  <text
                    v-if="shouldShowLabel(n)"
                    class="graph-node-label"
                    :x="n.x"
                    :y="n.y + nodeRadius(n) + Math.round(13 / Math.pow(zoom, 0.25))"
                    text-anchor="middle"
                    fill="var(--text)"
                    :font-size="labelFontSize"
                    :font-weight="activeNode?.id === n.id || n.id === hoveredNodeId || n.isHub ? 650 : 500"
                  >{{ formatNodeLabel(n) }}</text>
                </g>
              </g>
            </svg>

            <div class="graph-zoom-hud" role="toolbar" aria-label="图谱画布缩放控制">
              <button
                type="button"
                class="icon-btn"
                title="缩小画布"
                aria-label="缩小画布"
                @click="stepZoom(0.8)"
              >
                <UiIcon name="minimize" size="sm" />
              </button>
              <button
                type="button"
                class="btn quiet xs graph-zoom-pct"
                title="点击重置缩放并适应视口"
                @click="fitToViewport"
              >{{ zoomPercent }}%</button>
              <button
                type="button"
                class="icon-btn"
                title="放大画布"
                aria-label="放大画布"
                @click="stepZoom(1.25)"
              >
                <UiIcon name="plus" size="sm" />
              </button>
              <button
                v-if="focusedByClick"
                type="button"
                class="btn active-toggle xs"
                title="恢复全图视图"
                @click="focusedByClick = false"
              >退出聚焦</button>
            </div>

            <div v-if="activeEdge" class="edge-popover">
              <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;">
                <div style="display:flex;align-items:center;gap:6px;min-width:0;">
                  <span class="pill accent">{{ activeEdge.label }}</span>
                  <strong style="font-size:12.5px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">
                    {{ nodeTitle(activeEdge.from) }} → {{ nodeTitle(activeEdge.to) }}
                  </strong>
                </div>
                <button
                  type="button"
                  class="btn sm"
                  @click="emit('openWiki', activeEdge.from)"
                >打开笔记</button>
              </div>
              <div style="font-size:12.5px;color:var(--text-secondary);">
                关联依据：{{ activeEdge.snippet || '通过双链或共同引文建立关联' }}
              </div>
            </div>
          </template>
        </div>
      </div>

      <aside class="graph-side" aria-label="关联列表与待补充连接">
        <div>
          <div class="kicker" style="margin-bottom:6px;">关联列表（支持键盘上下切换）</div>
          <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;margin-bottom:8px;">
            <div style="display:flex;align-items:center;gap:6px;min-width:0;flex-wrap:wrap;">
              <span style="font-size:13.5px;font-weight:650;word-break:break-word;">
                {{ activeNode?.title || '未选中' }}
              </span>
              <span
                v-if="activeNode && zonePillInfo(activeNode.zone)"
                class="pill"
                :class="zonePillInfo(activeNode.zone)!.cls"
              >{{ zonePillInfo(activeNode.zone)!.label }}</span>
            </div>
            <button
              v-if="activeNode"
              type="button"
              class="btn quiet xs"
              style="flex:none;"
              @click="emit('openWiki', activeNode.id)"
            >打开</button>
          </div>

          <div style="display:flex;flex-direction:column;gap:5px;">
            <button
              v-for="e in activeNodeEdges"
              :key="e.id"
              type="button"
              class="list-item"
              :class="{ active: activeEdge?.id === e.id }"
              @click="selectedEdgeId = e.id"
              @focus="selectedEdgeId = e.id"
            >
              <div class="list-item-row">
                <span class="list-item-title">
                  {{ nodeTitle(activeNode && e.from === activeNode.id ? e.to : e.from) }}
                </span>
                <span class="pill">{{ e.label }}</span>
              </div>
              <span class="list-item-sub">{{ e.snippet || '双链关联' }}</span>
            </button>
            <p v-if="!activeNodeEdges.length" class="hint">此笔记暂无连接。</p>
          </div>
        </div>

        <div style="padding-top:12px;border-top:1px solid var(--line-subtle);">
          <div class="kicker" style="margin-bottom:8px;">可能遗漏的关联</div>
          <div v-if="graph?.gaps.length" style="display:flex;flex-direction:column;gap:10px;">
            <div v-for="gap in graph.gaps" :key="gap.id" class="cs-card">
              <div style="display:flex;justify-content:space-between;align-items:center;">
                <span class="pill warning">待补充关联</span>
                <button
                  type="button"
                  class="btn quiet xs"
                  @click="emit('dismissGap', gap.id)"
                >忽略</button>
              </div>
              <strong style="font-size:13px;">{{ gap.title }}</strong>
              <p style="font-size:12px;color:var(--text-secondary);">{{ gap.reason }}</p>
              <button
                type="button"
                class="btn primary sm"
                @click="emit('askGap', gap)"
              >让 AI 帮忙查证</button>
            </div>
          </div>
          <p v-else class="hint">当前图谱关联完整，没有待补充缺口。</p>
        </div>
      </aside>
    </div>
  </div>
</template>
