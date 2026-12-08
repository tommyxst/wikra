<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { api } from '../../api/client'
import { parseAppError, type UiError } from '../../api/errors'
import type {
  ConflictItem,
  ConflictStatus,
  DocumentDetail,
  InboxItemSummary,
  LintReport,
  OrganizeOverview,
  OverviewCard,
  OverviewHeatmapDay,
  OverviewLinkedPage,
  WikraOverview,
} from '../../m2'

type CardFilterKey = 'all' | 'decision' | 'synthesis' | 'concept' | 'entity'

const FILTER_TABS: Array<{ key: CardFilterKey; label: string }> = [
  { key: 'all', label: '全部' },
  { key: 'decision', label: '决策' },
  { key: 'synthesis', label: '综述' },
  { key: 'concept', label: '概念' },
  { key: 'entity', label: '实体' },
]

const CONFLICT_SEGMENTS: Array<{ label: string; status: Exclude<ConflictStatus, 'open'> }> = [
  { label: '保留旧说', status: 'keep_current' },
  { label: '采用新说', status: 'accept_incoming' },
  { label: '两者兼留', status: 'keep_both' },
]

const WEEKDAY_NAMES = ['周一', '周二', '周三', '周四', '周五', '周六', '周日']
const WEEKDAY_AXIS = ['一', '', '三', '', '五', '', '日']

const props = defineProps<{
  session: string
  overview: WikraOverview | null
  loading: boolean
  error: UiError | null
  organizeOverview: OrganizeOverview | null
  inboxItems: InboxItemSummary[]
  lintReport: LintReport | null
  revertingId: string
  resolvingConflict: boolean
}>()

const emit = defineEmits<{
  openWiki: [path: string]
  openRaw: [path: string]
  openInbox: [id: string]
  goLibrary: []
  goInbox: []
  goOrganize: []
  openConflict: [id: string]
  openCapture: []
  openSettings: []
  askPage: [card: OverviewCard]
  revertChangeset: [id: string]
  resolveConflict: [payload: { id: string; status: Exclude<ConflictStatus, 'open'>; resolutionNote?: string; wikiTarget?: string }]
  retry: []
  toast: [message: string]
}>()

// ============================================================================
// Bento Grid Cursor Specular Rim Light (Event-Driven, Zero Idle Loop)
// ============================================================================
const gridEl = ref<HTMLElement | null>(null)
let specularRaf = 0
let lastPointerX = -500
let lastPointerY = -500

function flushTileSpecular() {
  specularRaf = 0
  const grid = gridEl.value
  if (!grid) return
  const tiles = grid.querySelectorAll<HTMLElement>('.wk-tile')
  for (let i = 0; i < tiles.length; i++) {
    const el = tiles[i]
    const rect = el.getBoundingClientRect()
    el.style.setProperty('--mx', `${(lastPointerX - rect.left).toFixed(1)}px`)
    el.style.setProperty('--my', `${(lastPointerY - rect.top).toFixed(1)}px`)
  }
}

function handleGridPointerMove(e: PointerEvent) {
  lastPointerX = e.clientX
  lastPointerY = e.clientY
  if (!specularRaf) {
    specularRaf = window.requestAnimationFrame(flushTileSpecular)
  }
}

function handleGridPointerLeave() {
  if (specularRaf) {
    window.cancelAnimationFrame(specularRaf)
    specularRaf = 0
  }
  const grid = gridEl.value
  if (!grid) return
  const tiles = grid.querySelectorAll<HTMLElement>('.wk-tile')
  for (let i = 0; i < tiles.length; i++) {
    tiles[i].style.setProperty('--mx', '-500px')
    tiles[i].style.setProperty('--my', '-500px')
  }
}

// ============================================================================
// Tile 1: Core Knowledge Cover Flow State & Symmetrical Centering
// ============================================================================
const activeFilter = ref<CardFilterKey>('all')
const activeIndex = ref(0)
const activePath = ref('')
const isCompactStage = ref(false)
let lastWheelAt = 0

// Center card 3D tilt (user pointer only)
const tiltX = ref(0)
const tiltY = ref(0)
const sheenX = ref(50)
const sheenY = ref(50)
const tiltingCenter = ref(false)

const allCards = computed<OverviewCard[]>(() => props.overview?.cards ?? [])

const filteredRawCards = computed<OverviewCard[]>(() => {
  const list = allCards.value
  if (activeFilter.value === 'all') return list
  return list.filter((c) => (c.docType || '').toLowerCase() === activeFilter.value)
})

/**
 * Arrange priority-sorted cards into a symmetrical mountain around the center
 * so the highest-priority (or conflicting) card anchors dead-center with
 * balanced left and right 3D wings.
 */
const displayCards = computed<OverviewCard[]>(() => {
  const src = [...filteredRawCards.value]
  if (src.length <= 1) return src

  // Promote first conflicting card to priority #0 so it sits at center by default.
  const conflictIdx = src.findIndex((c) => c.hasConflict)
  if (conflictIdx > 0) {
    const [conflictCard] = src.splice(conflictIdx, 1)
    src.unshift(conflictCard)
  }

  const left: OverviewCard[] = []
  const right: OverviewCard[] = []
  for (let i = 1; i < src.length; i++) {
    if (i % 2 === 1) left.unshift(src[i])
    else right.push(src[i])
  }
  return [...left, src[0], ...right]
})

const defaultCenterIndex = computed(() => Math.floor(displayCards.value.length / 2))

watch(
  displayCards,
  (cards) => {
    if (cards.length === 0) {
      activeIndex.value = 0
      activePath.value = ''
      return
    }
    if (activePath.value) {
      const existing = cards.findIndex((c) => c.path === activePath.value)
      if (existing >= 0) {
        activeIndex.value = existing
        return
      }
    }
    const center = Math.min(cards.length - 1, Math.max(0, defaultCenterIndex.value))
    activeIndex.value = center
    activePath.value = cards[center].path
  },
  { immediate: true },
)

const activeCard = computed<OverviewCard | null>(() => {
  const cards = displayCards.value
  if (cards.length === 0) return null
  const idx = Math.min(cards.length - 1, Math.max(0, activeIndex.value))
  return cards[idx] ?? null
})

const activeFilterLabel = computed(
  () => FILTER_TABS.find((t) => t.key === activeFilter.value)?.label || '全部',
)

function setFilter(key: CardFilterKey) {
  if (activeFilter.value === key) return
  activeFilter.value = key
  activePath.value = ''
  resetCardTilt()
}

function setActiveIndex(idx: number) {
  const cards = displayCards.value
  if (cards.length === 0) return
  const clamped = Math.max(0, Math.min(cards.length - 1, idx))
  if (clamped === activeIndex.value && activePath.value === cards[clamped].path) return
  activeIndex.value = clamped
  activePath.value = cards[clamped].path
  resetCardTilt()
}

function stepCard(delta: number) {
  setActiveIndex(activeIndex.value + delta)
}

function handleStageWheel(e: WheelEvent) {
  if (displayCards.value.length <= 1) return
  const delta = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY
  if (Math.abs(delta) < 4) return
  e.preventDefault()
  const now = Date.now()
  if (now - lastWheelAt < 190) return
  lastWheelAt = now
  stepCard(delta > 0 ? 1 : -1)
}

function handleCenterPointerMove(e: PointerEvent, index: number) {
  if (index !== activeIndex.value) return
  const el = e.currentTarget as HTMLElement | null
  if (!el) return
  const rect = el.getBoundingClientRect()
  if (rect.width <= 0 || rect.height <= 0) return
  const px = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width))
  const py = Math.max(0, Math.min(1, (e.clientY - rect.top) / rect.height))
  tiltingCenter.value = true
  tiltY.value = (px - 0.5) * 9
  tiltX.value = (0.5 - py) * 7
  sheenX.value = px * 100
  sheenY.value = py * 100
}

function resetCardTilt() {
  tiltingCenter.value = false
  tiltX.value = 0
  tiltY.value = 0
  sheenX.value = 50
  sheenY.value = 50
}

function cardStyle(index: number): Record<string, string> {
  const offset = index - activeIndex.value
  const abs = Math.abs(offset)
  const visible = abs <= 2
  const spacing = isCompactStage.value ? 132 : 188
  const tx = offset * spacing
  const tz = -abs * 130
  const ry = offset === 0 ? 0 : offset > 0 ? -25 : 25
  const sc = offset === 0 ? 1 : Math.max(0.76, 1 - abs * 0.115)
  const op = visible ? (offset === 0 ? 1 : abs === 1 ? 0.68 : 0.32) : 0
  const blur = offset === 0 ? 0 : abs === 1 ? 0.35 : 1.4

  const transform = offset === 0
    ? `translate3d(0px, 0px, 0px) rotateX(${tiltX.value.toFixed(2)}deg) rotateY(${tiltY.value.toFixed(2)}deg) scale(1)`
    : `translate3d(${tx}px, 0px, ${tz}px) rotateY(${ry}deg) scale(${sc.toFixed(3)})`

  return {
    transform,
    opacity: String(op),
    zIndex: String(20 - abs),
    filter: blur > 0 ? `blur(${blur}px)` : 'none',
    pointerEvents: visible ? 'auto' : 'none',
    '--cx': `${sheenX.value.toFixed(1)}%`,
    '--cy': `${sheenY.value.toFixed(1)}%`,
  }
}

function handleCardClick(card: OverviewCard, index: number) {
  if (index !== activeIndex.value) {
    setActiveIndex(index)
    return
  }
  void openDrawer(card)
}

function formatCardDate(raw: string | null | undefined): string {
  if (!raw) return '近期更新'
  const m = raw.match(/(\d{4})-(\d{2})-(\d{2})/)
  if (m) return `${m[2]}/${m[3]}`
  return raw.slice(0, 10)
}

// ============================================================================
// Slide-Over Document & Provenance Drawer
// ============================================================================
const drawerOpen = ref(false)
const drawerCard = ref<OverviewCard | null>(null)
const drawerDetail = ref<DocumentDetail | null>(null)
const drawerLoading = ref(false)
const drawerError = ref<UiError | null>(null)
let drawerReqSeq = 0

async function openDrawer(card: OverviewCard) {
  drawerCard.value = card
  drawerDetail.value = null
  drawerError.value = null
  drawerOpen.value = true

  if (!props.session) return
  const seq = ++drawerReqSeq
  drawerLoading.value = true
  try {
    const detail = await api.readDocumentDetail(props.session, card.path)
    if (seq === drawerReqSeq) {
      drawerDetail.value = detail
    }
  } catch (err) {
    if (seq === drawerReqSeq) {
      drawerError.value = parseAppError(err)
    }
  } finally {
    if (seq === drawerReqSeq) {
      drawerLoading.value = false
    }
  }
}

function closeDrawer() {
  drawerOpen.value = false
}

const drawerBodyExcerpt = computed(() => {
  const detail = drawerDetail.value
  const card = drawerCard.value
  if (detail?.body) {
    // Strip frontmatter, headings, html comments, and citation tags to show clean readable body preview.
    const cleaned = detail.body
      .replace(/^---[\s\S]*?---\s*/m, '')
      .replace(/<!--[\s\S]*?-->/g, '')
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter((line) => line && !line.startsWith('#') && !line.startsWith('>') && !line.startsWith('|'))
      .join(' ')
      .replace(/\[\[([^\]|]+)\|([^\]]+)\]\]/g, '$2')
      .replace(/\[\[([^\]]+)\]\]/g, '$1')
      .replace(/\[s\d+\]/gi, '')
      .replace(/\s+/g, ' ')
      .trim()
    if (cleaned) {
      return cleaned.length > 260 ? `${cleaned.slice(0, 260)}…` : cleaned
    }
  }
  return card?.summary || '暂无正文摘录，点击下方「打开完整编辑页」查看与编辑全文。'
})

// ============================================================================
// Tile 2: Provenance & Linked Lineage Wires (Exact DOM Geometry, Reactive SVG)
// ============================================================================
interface LineageWire {
  key: string
  d: string
  px: number
  py: number
  isConflict: boolean
}

const lineageStageEl = ref<HTMLElement | null>(null)
const lineageHubEl = ref<HTMLElement | null>(null)
const lineageSize = ref({ w: 300, h: 160 })
const lineageWires = ref<LineageWire[]>([])
const litWireKey = ref<string | null>(null)
let lineageObserver: ResizeObserver | null = null

const visibleRawSources = computed(() => (activeCard.value?.rawSources ?? []).slice(0, 3))
const visibleLinks = computed(() => (activeCard.value?.links ?? []).slice(0, 3))

function measureLineageWires() {
  const stage = lineageStageEl.value
  const hub = lineageHubEl.value
  if (!stage || !hub) {
    lineageWires.value = []
    return
  }
  const sRect = stage.getBoundingClientRect()
  if (sRect.width <= 0 || sRect.height <= 0) return

  lineageSize.value = { w: Math.round(sRect.width), h: Math.round(sRect.height) }
  const hRect = hub.getBoundingClientRect()
  const hx = hRect.left - sRect.left + hRect.width / 2
  const hy = hRect.top - sRect.top + hRect.height / 2
  const hr = hRect.width / 2
  const isConflict = Boolean(activeCard.value?.hasConflict)

  const wires: LineageWire[] = []

  const leftNodes = stage.querySelectorAll<HTMLElement>('.ln-col.left .ln-node')
  leftNodes.forEach((node, idx) => {
    const nr = node.getBoundingClientRect()
    const x1 = nr.right - sRect.left + 2
    const y1 = nr.top - sRect.top + nr.height / 2
    const x2 = hx - hr - 3
    const y2 = hy
    const mx = (x1 + x2) / 2
    wires.push({
      key: `raw-${idx}`,
      d: `M ${x1.toFixed(1)} ${y1.toFixed(1)} C ${mx.toFixed(1)} ${y1.toFixed(1)}, ${mx.toFixed(1)} ${y2.toFixed(1)}, ${x2.toFixed(1)} ${y2.toFixed(1)}`,
      px: Number(x1.toFixed(1)),
      py: Number(y1.toFixed(1)),
      isConflict,
    })
  })

  const rightNodes = stage.querySelectorAll<HTMLElement>('.ln-col.right .ln-node')
  rightNodes.forEach((node, idx) => {
    const nr = node.getBoundingClientRect()
    const x1 = hx + hr + 3
    const y1 = hy
    const x2 = nr.left - sRect.left - 2
    const y2 = nr.top - sRect.top + nr.height / 2
    const mx = (x1 + x2) / 2
    wires.push({
      key: `link-${idx}`,
      d: `M ${x1.toFixed(1)} ${y1.toFixed(1)} C ${mx.toFixed(1)} ${y1.toFixed(1)}, ${mx.toFixed(1)} ${y2.toFixed(1)}, ${x2.toFixed(1)} ${y2.toFixed(1)}`,
      px: Number(x2.toFixed(1)),
      py: Number(y2.toFixed(1)),
      isConflict: false,
    })
  })

  lineageWires.value = wires
}

watch(
  [activeCard, visibleRawSources, visibleLinks],
  () => {
    litWireKey.value = null
    void nextTick(() => measureLineageWires())
  },
  { flush: 'post' },
)

function handleClickLineageLink(link: OverviewLinkedPage) {
  const existsInAll = allCards.value.some((c) => c.path === link.path)
  if (!existsInAll) {
    emit('openWiki', link.path)
    return
  }
  const inCurrent = displayCards.value.findIndex((c) => c.path === link.path)
  if (inCurrent >= 0) {
    setActiveIndex(inCurrent)
    return
  }
  // Card exists in overview but is hidden by current type filter: reset to 'all' and focus it.
  activePath.value = link.path
  activeFilter.value = 'all'
}

// ============================================================================
// Tile 3: 18-Week Compile Heatmap
// ============================================================================
const hoveredHeatmapDate = ref<string | null>(null)
const pinnedHeatmapDate = ref<string | null>(null)

const heatmapDays = computed<OverviewHeatmapDay[]>(() => {
  const days = props.overview?.heatmap ?? []
  if (days.length > 0) return days
  // Calm empty placeholder 18x7 matrix while first load completes.
  const empty: OverviewHeatmapDay[] = []
  for (let i = 0; i < 126; i++) {
    empty.push({
      date: `placeholder-${i}`,
      weekday: i % 7,
      isToday: false,
      isFuture: true,
      compiles: 0,
      citations: 0,
      dropped: 0,
      level: 0,
    })
  }
  return empty
})

const heatmapColsCount = computed(() => Math.max(1, Math.ceil(heatmapDays.value.length / 7)))

const heatmapMonthLabels = computed<string[]>(() => {
  const days = props.overview?.heatmap ?? []
  const cols = heatmapColsCount.value
  const labels = Array<string>(cols).fill('')
  if (days.length === 0) return labels

  let prevMonth = -1
  for (let c = 0; c < cols; c++) {
    const day = days[c * 7]
    if (!day) continue
    const m = parseMonthNum(day.date)
    if (m <= 0) continue
    if (m !== prevMonth) {
      if (c === 1 && labels[0]) {
        labels[0] = ''
      }
      labels[c] = `${m}月`
      prevMonth = m
    }
  }
  return labels
})

const defaultHeatmapDay = computed<OverviewHeatmapDay | null>(() => {
  const days = props.overview?.heatmap ?? []
  if (days.length === 0) return null
  const today = days.find((d) => d.isToday)
  if (today) return today
  for (let i = days.length - 1; i >= 0; i--) {
    if (!days[i].isFuture) return days[i]
  }
  return days[days.length - 1]
})

const activeHeatmapDay = computed<OverviewHeatmapDay | null>(() => {
  const days = props.overview?.heatmap ?? []
  if (days.length === 0) return null
  const targetDate = hoveredHeatmapDate.value || pinnedHeatmapDate.value
  if (targetDate) {
    const found = days.find((d) => d.date === targetDate && !d.isFuture)
    if (found) return found
  }
  return defaultHeatmapDay.value
})

function togglePinHeatmapDay(day: OverviewHeatmapDay) {
  if (day.isFuture) return
  pinnedHeatmapDate.value = pinnedHeatmapDate.value === day.date ? null : day.date
}

function parseMonthNum(dateStr: string): number {
  const m = dateStr.match(/^\d{4}-(\d{2})-(\d{2})$/)
  return m ? Number(m[1]) : 0
}

function formatMonthDay(dateStr: string): string {
  const m = dateStr.match(/^\d{4}-(\d{2})-(\d{2})$/)
  return m ? `${m[1]}/${m[2]}` : dateStr
}

function formatHeatmapDateLabel(day: OverviewHeatmapDay | null): string {
  if (!day || day.date.startsWith('placeholder-')) return '暂无记录'
  const md = formatMonthDay(day.date)
  if (day.isToday) return `${md} · 今日`
  const wdIdx = day.weekday >= 0 && day.weekday <= 6 ? day.weekday : 0
  return `${md} · ${WEEKDAY_NAMES[wdIdx]}`
}

// ============================================================================
// Tile 4: Conflict Arbitration ↔ Static Health Check
// ============================================================================
const segIndex = ref(1) // Default: 采用新说 (accept_incoming)

const openConflicts = computed<ConflictItem[]>(() =>
  (props.organizeOverview?.conflicts ?? []).filter((c) => c.status === 'open'),
)

const activeConflict = computed<ConflictItem | null>(() => openConflicts.value[0] ?? null)

watch(
  () => activeConflict.value?.id,
  () => {
    segIndex.value = 1
  },
)

const openLintCount = computed(() => {
  const findings = props.lintReport?.findings ?? []
  return findings.filter(
    (f) => !f.dismissed && (f.severity === 'error' || f.severity === 'warn'),
  ).length
})

function shortPathName(path: string | null | undefined): string {
  if (!path) return '来源文档'
  const base = path.split('/').pop()?.replace(/\.md$/i, '') || path
  return base.length > 18 ? `${base.slice(0, 18)}…` : base
}

function resolveOverviewWikiTarget(conflict: ConflictItem): string | undefined {
  const cardPaths = new Set(allCards.value.map((c) => c.path))
  if (conflict.currentPath && cardPaths.has(conflict.currentPath)) return conflict.currentPath
  if (conflict.incomingPath && cardPaths.has(conflict.incomingPath)) return conflict.incomingPath
  return undefined
}

function submitInlineConflict() {
  const conflict = activeConflict.value
  if (!conflict || props.resolvingConflict) return
  const choice = CONFLICT_SEGMENTS[segIndex.value] ?? CONFLICT_SEGMENTS[1]
  emit('resolveConflict', {
    id: conflict.id,
    status: choice.status,
    resolutionNote: choice.status === 'keep_both' ? '总览页确认保留双方观点并存' : undefined,
    wikiTarget: resolveOverviewWikiTarget(conflict),
  })
}

// ============================================================================
// Tile 5: Recent Changesets Ledger
// ============================================================================
const recentChangesets = computed(() => (props.organizeOverview?.changesets ?? []).slice(0, 3))

function isNoopChangeset(cs: { status: string; pagePaths: string[]; ops: unknown[] }): boolean {
  return cs.status === 'noop' || (cs.status === 'applied' && cs.pagePaths.length === 0 && cs.ops.length === 0)
}

// ============================================================================
// Tile 6: Pending Inbox & Read-only MCP Bar (Magnetic Pull Button)
// ============================================================================
const pendingInboxItems = computed<InboxItemSummary[]>(() =>
  props.inboxItems.filter((i) => i.state === 'unread' || i.state === 'reading'),
)
const topPendingInbox = computed(() => pendingInboxItems.value.slice(0, 2))

const mcpStatus = computed(() => props.overview?.mcp ?? null)
const mcpReady = computed(() => Boolean(mcpStatus.value?.ready))
const mcpCopied = ref(false)
let mcpCopyTimer: number | undefined

const magX = ref(0)
const magY = ref(0)

function handleMagMove(e: PointerEvent) {
  const el = e.currentTarget as HTMLElement | null
  if (!el) return
  const r = el.getBoundingClientRect()
  magX.value = (e.clientX - r.left - r.width / 2) * 0.24
  magY.value = (e.clientY - r.top - r.height / 2) * 0.24
}

function resetMag() {
  magX.value = 0
  magY.value = 0
}

async function handleMcpAction() {
  const mcp = mcpStatus.value
  if (!mcp || !mcp.ready || !mcp.mcpJsonSnippet) {
    emit('openSettings')
    return
  }
  try {
    await navigator.clipboard.writeText(mcp.mcpJsonSnippet)
    mcpCopied.value = true
    window.clearTimeout(mcpCopyTimer)
    mcpCopyTimer = window.setTimeout(() => {
      mcpCopied.value = false
    }, 1800)
    emit('toast', '已复制只读 MCP 配置 JSON，可直接粘贴到外部 AI 客户端')
  } catch {
    emit('toast', '无法访问剪贴板，请前往「设置」复制 MCP 配置')
  }
}

// ============================================================================
// Keyboard & Responsive Lifecycle
// ============================================================================
function updateCompactFlag() {
  isCompactStage.value = window.innerWidth < 760
}

function handleOverviewKeydown(e: KeyboardEvent) {
  if (e.isComposing || e.keyCode === 229) return

  if (e.key === 'Escape' && drawerOpen.value) {
    e.preventDefault()
    e.stopPropagation()
    closeDrawer()
    return
  }

  const target = e.target as HTMLElement | null
  if (
    target
    && (target.tagName === 'INPUT'
      || target.tagName === 'TEXTAREA'
      || target.tagName === 'SELECT'
      || target.isContentEditable)
  ) {
    return
  }
  if (document.querySelector('.overlay-layer')) return
  if (drawerOpen.value || displayCards.value.length <= 1) return

  if (e.key === 'ArrowLeft') {
    e.preventDefault()
    stepCard(-1)
  } else if (e.key === 'ArrowRight') {
    e.preventDefault()
    stepCard(1)
  }
}

watch(
  lineageStageEl,
  (el, prev) => {
    if (lineageObserver && prev) {
      lineageObserver.unobserve(prev)
    }
    if (el) {
      if (typeof ResizeObserver !== 'undefined') {
        if (!lineageObserver) {
          lineageObserver = new ResizeObserver(() => {
            measureLineageWires()
          })
        }
        lineageObserver.observe(el)
      }
      void nextTick(() => measureLineageWires())
    }
  },
  { flush: 'post' },
)

onMounted(() => {
  updateCompactFlag()
  window.addEventListener('resize', updateCompactFlag)
  window.addEventListener('keydown', handleOverviewKeydown)
  void nextTick(() => measureLineageWires())
})

onUnmounted(() => {
  window.removeEventListener('resize', updateCompactFlag)
  window.removeEventListener('keydown', handleOverviewKeydown)
  window.clearTimeout(mcpCopyTimer)
  if (specularRaf) {
    window.cancelAnimationFrame(specularRaf)
    specularRaf = 0
  }
  if (lineageObserver) {
    lineageObserver.disconnect()
    lineageObserver = null
  }
})
</script>

<template>
  <div class="wk-ov">
    <div class="wk-ov-scroll">
      <!-- Initial Loading / Error Banner when overview has not loaded yet -->
      <div v-if="error && !overview" class="ov-state-center">
        <div class="ov-state-card">
          <h3>总览数据暂时无法加载</h3>
          <p>{{ error.safeMessage }}</p>
          <div class="ov-state-actions">
            <button type="button" class="btn-silver" @click="emit('retry')">重新加载</button>
            <button type="button" class="btn-ghost" @click="emit('goLibrary')">前往知识库</button>
          </div>
        </div>
      </div>

      <div v-else-if="loading && !overview" class="ov-state-center">
        <div class="ov-state-card">
          <h3>正在聚合知识库总览…</h3>
          <p>正在读取核心知识页、原文出处、近期整理轨迹与外部工具状态。</p>
        </div>
      </div>

      <!-- 3x3 Bento Instrument Grid -->
      <div
        v-else
        ref="gridEl"
        class="wk-ov-grid"
        @pointermove="handleGridPointerMove"
        @pointerleave="handleGridPointerLeave"
      >
        <!-- ================================================================
             TILE 1 (2x2) · Core Knowledge 3D Cover Flow
             ================================================================ -->
        <section class="wk-tile span-hero" aria-label="核心知识漫游">
          <div class="tile-head">
            <div class="tile-head-text">
              <span class="tile-title">核心知识漫游</span>
              <span class="tile-sub">滚轮或点击两侧卡片翻阅 · 实时核验原文原话</span>
            </div>
            <div class="filter-tabs" role="tablist" aria-label="按类型筛选知识页">
              <button
                v-for="tab in FILTER_TABS"
                :key="tab.key"
                type="button"
                role="tab"
                class="ftab"
                :class="{ active: activeFilter === tab.key }"
                :aria-selected="activeFilter === tab.key"
                @click="setFilter(tab.key)"
              >{{ tab.label }}</button>
            </div>
          </div>

          <!-- Empty Vault Guide -->
          <div v-if="allCards.length === 0" class="hero-empty">
            <div class="hero-empty-card">
              <span class="hero-empty-kicker">知识总览 · 起步引导</span>
              <h3>知识库刚刚起步</h3>
              <p>
                随时按下全局快捷键记下一条想法，或新建第一篇知识页。经过整理后，这里会自动展示你的核心知识漫游卡片、原文逐字核验与知识成长轨迹。
              </p>
              <div class="hero-empty-actions">
                <button type="button" class="btn-silver" @click="emit('openCapture')">随手记一条</button>
                <button type="button" class="btn-ghost" @click="emit('goLibrary')">去知识库新建</button>
              </div>
            </div>
          </div>

          <!-- Filtered Category Empty -->
          <div v-else-if="displayCards.length === 0" class="hero-empty">
            <div class="hero-empty-card compact">
              <h3>「{{ activeFilterLabel }}」分类下暂无知识页</h3>
              <p>当前知识库共有 {{ allCards.length }} 篇核心知识页，可切换回全部浏览。</p>
              <div class="hero-empty-actions">
                <button type="button" class="btn-ghost" @click="setFilter('all')">查看全部知识页</button>
              </div>
            </div>
          </div>

          <!-- 3D Cover Flow Stage + Verbatim Strip + Scrub Controls -->
          <template v-else>
            <div
              class="cf-stage"
              role="region"
              aria-label="知识卡片漫游舞台"
              @wheel="handleStageWheel"
            >
              <div
                v-for="(card, idx) in displayCards"
                :key="card.path"
                class="cf-card"
                :class="{
                  'is-center': idx === activeIndex,
                  'is-tilting': idx === activeIndex && tiltingCenter,
                  'is-conflict': card.hasConflict,
                }"
                :style="cardStyle(idx)"
                role="button"
                tabindex="0"
                :aria-label="`${card.title}，${card.citationCount} 处出处`"
                @click="handleCardClick(card, idx)"
                @keydown.enter.prevent="handleCardClick(card, idx)"
                @keydown.space.prevent="handleCardClick(card, idx)"
                @pointermove="handleCenterPointerMove($event, idx)"
                @pointerleave="idx === activeIndex && resetCardTilt()"
              >
                <div class="cf-card-sheen" />
                <div class="cf-top">
                  <span class="cf-tag" :class="{ 'is-conflict': card.hasConflict }">
                    {{ card.hasConflict ? `分歧待裁决 · ${card.typeLabel || '知识页'}` : `${card.code} · ${card.typeLabel || '知识页'}` }}
                  </span>
                  <span class="cf-cite">{{ card.citationCount }} 处出处</span>
                </div>
                <h3>{{ card.title }}</h3>
                <p class="cf-desc">{{ card.summary || '点击打开详情抽屉查看正文摘录与原文引文。' }}</p>
                <div class="cf-foot">
                  <span>{{ card.folder || '知识库' }} · {{ formatCardDate(card.updatedAt) }}</span>
                  <span class="cf-open-hint" :class="{ 'is-conflict': card.hasConflict }">
                    {{ card.hasConflict ? '查看分歧 →' : '打开详情 →' }}
                  </span>
                </div>
              </div>
            </div>

            <!-- Live Verbatim Evidence Strip -->
            <div v-if="activeCard" class="quote-strip">
              <div :key="activeCard.path" class="quote-reveal">
                <template v-if="activeCard.quote">
                  <span class="quote-badge" :class="{ soft: !activeCard.quote.verified }">
                    {{ activeCard.quote.verified ? '原文逐字核验' : '原文引文' }}
                  </span>
                  <span class="quote-text">“{{ activeCard.quote.text }}”</span>
                  <button
                    v-if="activeCard.quote.rawPath"
                    type="button"
                    class="quote-src is-link"
                    :title="`打开原文：${activeCard.quote.rawPath}`"
                    @click="emit('openRaw', activeCard.quote.rawPath)"
                  >— {{ activeCard.quote.sourceLabel }}</button>
                  <span v-else class="quote-src">— {{ activeCard.quote.sourceLabel }}</span>
                </template>
                <template v-else>
                  <span class="quote-badge muted">待补出处</span>
                  <button
                    type="button"
                    class="quote-fallback"
                    @click="emit('openWiki', activeCard.path)"
                  >该页暂未绑定原文引文，点击打开正文补充 →</button>
                </template>
              </div>
            </div>

            <!-- Precision Notch Scrub Track & Actions -->
            <div v-if="activeCard" class="cf-controls">
              <div class="scrub-group">
                <div class="notch-track" role="tablist" aria-label="漫游位置刻度">
                  <button
                    v-for="(card, idx) in displayCards"
                    :key="card.path"
                    type="button"
                    class="notch"
                    :class="{ active: idx === activeIndex, 'has-conflict': card.hasConflict }"
                    :title="card.title"
                    :aria-label="`切换到第 ${idx + 1} 张：${card.title}`"
                    @click="setActiveIndex(idx)"
                  />
                </div>
                <div class="arrow-btns">
                  <button
                    type="button"
                    class="arrow-btn"
                    title="上一张 (←)"
                    aria-label="上一张知识卡片"
                    :disabled="activeIndex <= 0"
                    @click="stepCard(-1)"
                  >←</button>
                  <button
                    type="button"
                    class="arrow-btn"
                    title="下一张 (→)"
                    aria-label="下一张知识卡片"
                    :disabled="activeIndex >= displayCards.length - 1"
                    @click="stepCard(1)"
                  >→</button>
                </div>
              </div>

              <div class="cf-actions">
                <button
                  type="button"
                  class="btn-ghost"
                  @click="emit('askPage', activeCard)"
                >带这页问 AI</button>
                <button
                  type="button"
                  class="btn-silver"
                  @click="emit('openWiki', activeCard.path)"
                >打开正文</button>
              </div>
            </div>
          </template>
        </section>

        <!-- ================================================================
             TILE 2 (Top Right) · Provenance & Linked Lineage Radar
             ================================================================ -->
        <section class="wk-tile span-radar" aria-label="来源与关联脉络">
          <div class="tile-head">
            <span class="tile-title">来源与关联脉络</span>
            <span class="tile-meta mono">{{ activeCard?.code || '—' }}</span>
          </div>

          <div class="lineage-cols-hdr">
            <span>原文 raw/</span>
            <span class="hdr-mid">核验</span>
            <span class="hdr-right">关联 wiki/</span>
          </div>

          <div ref="lineageStageEl" class="lineage-stage">
            <svg
              class="lineage-svg"
              :viewBox="`0 0 ${lineageSize.w} ${lineageSize.h}`"
              :width="lineageSize.w"
              :height="lineageSize.h"
              aria-hidden="true"
            >
              <path
                v-for="w in lineageWires"
                :key="w.key"
                :d="w.d"
                class="ln-wire"
                :class="{ lit: litWireKey === w.key, conflict: w.isConflict }"
              />
              <circle
                v-for="w in lineageWires"
                :key="`${w.key}-pin`"
                :cx="w.px"
                :cy="w.py"
                r="2.2"
                class="ln-pin"
                :class="{ lit: litWireKey === w.key }"
              />
            </svg>

            <div class="ln-col left">
              <template v-if="visibleRawSources.length > 0">
                <button
                  v-for="(src, idx) in visibleRawSources"
                  :key="src.path"
                  type="button"
                  class="ln-node"
                  :title="`打开原文：${src.path}`"
                  @mouseenter="litWireKey = `raw-${idx}`"
                  @mouseleave="litWireKey = null"
                  @click="emit('openRaw', src.path)"
                >
                  <span class="ln-name">{{ src.name }}</span>
                  <span class="ln-kind">{{ src.kindLabel || (src.kind === 'clip' ? '剪藏' : '快记') }}</span>
                </button>
              </template>
              <div v-else class="ln-empty">暂无原文出处</div>
            </div>

            <div class="ln-center">
              <div
                ref="lineageHubEl"
                class="ln-hub"
                :class="{ 'has-conflict': Boolean(activeCard?.hasConflict) }"
                :title="activeCard ? `当前知识页共核验 ${activeCard.citationCount} 处原文出处` : '核验中心'"
              >
                <span class="ln-hub-num">{{ activeCard?.citationCount ?? 0 }}</span>
                <span class="ln-hub-lbl">处出处</span>
              </div>
            </div>

            <div class="ln-col right">
              <template v-if="visibleLinks.length > 0">
                <button
                  v-for="(link, idx) in visibleLinks"
                  :key="link.path"
                  type="button"
                  class="ln-node"
                  :title="`跳转到关联页：${link.title}`"
                  @mouseenter="litWireKey = `link-${idx}`"
                  @mouseleave="litWireKey = null"
                  @click="handleClickLineageLink(link)"
                >
                  <span class="ln-name">{{ link.shortTitle || link.title }}</span>
                  <span class="ln-kind">关联</span>
                </button>
              </template>
              <div v-else class="ln-empty">暂无关联知识页</div>
            </div>
          </div>

          <div class="lineage-foot">
            <span>{{ activeCard?.rawSources.length ?? 0 }} 篇原文 · {{ activeCard?.links.length ?? 0 }} 篇关联页</span>
            <span>点击核对或跳转</span>
          </div>
        </section>

        <!-- ================================================================
             TILE 3 (Mid Right) · 18-Week Compile Heatmap
             ================================================================ -->
        <section class="wk-tile span-wave" aria-label="近期整理热力图">
          <div class="tile-head">
            <span class="tile-title">近期整理热力图</span>
            <span class="tile-meta mono">近 18 周 · {{ overview?.totalCompiles18w ?? 0 }} 次</span>
          </div>

          <div class="hm-readout">
            <div class="hm-readout-left">
              <div class="hm-date mono">{{ formatHeatmapDateLabel(activeHeatmapDay) }}</div>
              <div class="hm-metric">
                <span class="hm-big mono">{{ String(activeHeatmapDay?.compiles ?? 0).padStart(2, '0') }}</span>
                <span class="hm-unit">
                  <template v-if="(activeHeatmapDay?.compiles ?? 0) > 0">
                    次增量整理 · 写入 {{ activeHeatmapDay?.citations ?? 0 }} 处出处
                  </template>
                  <template v-else>当日未触发整理</template>
                </span>
              </div>
            </div>
            <div class="hm-sub">
              <template v-if="(activeHeatmapDay?.dropped ?? 0) > 0">
                自动滤除 {{ activeHeatmapDay?.dropped }} 条<br>无出处结论
              </template>
              <template v-else-if="(activeHeatmapDay?.compiles ?? 0) > 0">
                当日全部结论<br>通过原文核验
              </template>
              <template v-else>
                当日仅静默<br>留存原文
              </template>
            </div>
          </div>

          <div class="hm-wrap">
            <div
              class="hm-months"
              :style="{ gridTemplateColumns: `repeat(${heatmapColsCount}, 1fr)` }"
            >
              <span v-for="(label, idx) in heatmapMonthLabels" :key="idx" class="hm-month-lbl">
                {{ label }}
              </span>
            </div>
            <div class="hm-grid-body">
              <div class="hm-weekdays" aria-hidden="true">
                <span v-for="(wd, idx) in WEEKDAY_AXIS" :key="idx">{{ wd }}</span>
              </div>
              <div
                class="hm-cells"
                :style="{ gridTemplateColumns: `repeat(${heatmapColsCount}, 1fr)` }"
              >
                <button
                  v-for="day in heatmapDays"
                  :key="day.date"
                  type="button"
                  class="hm-cell"
                  :data-lv="day.level"
                  :class="{
                    'is-today': day.isToday,
                    'is-future': day.isFuture,
                    'is-active': !day.isFuture && activeHeatmapDay?.date === day.date,
                  }"
                  :disabled="day.isFuture"
                  :aria-label="day.isFuture ? '未来日期' : `${day.date}：${day.compiles} 次整理`"
                  @mouseenter="!day.isFuture && (hoveredHeatmapDate = day.date)"
                  @mouseleave="hoveredHeatmapDate = null"
                  @click="togglePinHeatmapDay(day)"
                />
              </div>
            </div>
          </div>

          <div class="hm-foot">
            <span class="hm-foot-note">
              <template v-if="(overview?.totalCompiles18w ?? 0) === 0">
                随手记并整理后，这里会自动记录每天的知识成长轨迹
              </template>
              <template v-else-if="pinnedHeatmapDate">
                已固定 {{ formatMonthDay(pinnedHeatmapDate) }} · 再次点击取消
              </template>
              <template v-else>
                悬停或点击方格查看单日整理明细
              </template>
            </span>
            <div class="hm-legend" aria-hidden="true">
              <span>少</span>
              <span class="hm-swatch" data-lv="0" />
              <span class="hm-swatch" data-lv="1" />
              <span class="hm-swatch" data-lv="2" />
              <span class="hm-swatch" data-lv="3" />
              <span class="hm-swatch" data-lv="4" />
              <span>多</span>
            </div>
          </div>
        </section>

        <!-- ================================================================
             TILE 4 (Bottom Left) · Conflict Arbitration ↔ Static Health Ring
             ================================================================ -->
        <section class="wk-tile span-conflict" aria-label="观点分歧裁决与健康检查">
          <template v-if="activeConflict">
            <div class="tile-head">
              <span class="tile-title truncate" :title="`观点分歧 · ${activeConflict.topic}`">
                观点分歧 · {{ activeConflict.topic }}
              </span>
              <button
                type="button"
                class="tile-meta-btn amber"
                title="前往完整左右对比页查看全部待确认分歧"
                @click="emit('openConflict', activeConflict.id)"
              >{{ openConflicts.length }} 处待确认</button>
            </div>

            <div class="cf-claims">
              <div class="claim-box">
                <div class="claim-head">
                  <strong>{{ activeConflict.currentLabel || '现有说法' }}</strong>
                  <span class="claim-src mono">{{ shortPathName(activeConflict.currentPath) }}</span>
                </div>
                <p>{{ activeConflict.currentText }}</p>
              </div>
              <div class="claim-box">
                <div class="claim-head">
                  <strong>{{ activeConflict.incomingLabel || '新说法' }}</strong>
                  <span class="claim-src mono">{{ shortPathName(activeConflict.incomingPath) }}</span>
                </div>
                <p>{{ activeConflict.incomingText }}</p>
              </div>
            </div>

            <div class="seg-ctrl" role="radiogroup" aria-label="分歧裁决方式">
              <div
                class="seg-thumb"
                :style="{ transform: `translateX(${segIndex * 100}%)` }"
              />
              <button
                v-for="(seg, idx) in CONFLICT_SEGMENTS"
                :key="seg.status"
                type="button"
                role="radio"
                class="seg-opt"
                :class="{ active: segIndex === idx }"
                :aria-checked="segIndex === idx"
                :disabled="resolvingConflict"
                @click="segIndex = idx"
              >{{ seg.label }}</button>
            </div>

            <button
              type="button"
              class="btn-silver full"
              :disabled="resolvingConflict"
              @click="submitInlineConflict"
            >
              {{
                resolvingConflict
                  ? '正在写入知识页…'
                  : `确认「${CONFLICT_SEGMENTS[segIndex].label}」并写入知识页`
              }}
            </button>
          </template>

          <!-- Static Concentric Health Rings (ZERO idle animations!) -->
          <template v-else>
            <div class="tile-head">
              <span class="tile-title">知识库健康检查</span>
              <span class="tile-meta mono" :class="{ amber: openLintCount > 0 }">
                {{ openLintCount > 0 ? `${openLintCount} 处待检` : 'ALL CLEAR' }}
              </span>
            </div>

            <div class="health-wrap">
              <div class="static-ring" :class="{ warn: openLintCount > 0 }" aria-hidden="true">
                <div class="sr-ring sr-outer" />
                <div class="sr-ring sr-mid" />
                <div class="sr-ring sr-inner" />
                <div class="sr-core">
                  <svg v-if="openLintCount === 0" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round">
                    <polyline points="20 6 9 17 4 12" />
                  </svg>
                  <svg v-else viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M12 9v4" />
                    <path d="M12 17h.01" />
                    <path d="M10.3 3.9 2.4 17.5a2 2 0 0 0 1.7 3h15.8a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0Z" />
                  </svg>
                </div>
              </div>

              <div class="health-title">
                {{ openLintCount === 0 ? '链接与原文出处全部完好' : `发现 ${openLintCount} 处链接或出处待处理` }}
              </div>
              <div v-if="openLintCount === 0" class="health-sub">
                暂无观点分歧 · 所有知识页均可安全复用
              </div>
              <button
                v-else
                type="button"
                class="btn-ghost xs"
                @click="emit('goOrganize')"
              >去整理页巡检</button>
            </div>
          </template>
        </section>

        <!-- ================================================================
             TILE 5 (Bottom Center) · Recent Changesets Ledger
             ================================================================ -->
        <section class="wk-tile span-ledger" aria-label="最近长出了什么">
          <div class="tile-head">
            <span class="tile-title">最近长出了什么</span>
            <button type="button" class="tile-meta-btn" @click="emit('goOrganize')">全部记录</button>
          </div>

          <div v-if="recentChangesets.length > 0" class="ledger-list">
            <div
              v-for="cs in recentChangesets"
              :key="cs.id"
              class="ledger-row"
              :class="{ reverted: cs.status === 'reverted' }"
              role="button"
              tabindex="0"
              @click="emit('goOrganize')"
              @keydown.enter.prevent="emit('goOrganize')"
            >
              <div class="lr-main">
                <div class="lr-title" :title="cs.summary">{{ cs.summary }}</div>
                <div class="lr-meta">
                  <template v-if="isNoopChangeset(cs)">
                    {{ cs.time }} · AI 评估暂无需写入
                  </template>
                  <template v-else>
                    {{ cs.time }} · 涉及 {{ cs.pagePaths.length }} 篇<template v-if="cs.droppedClaims > 0"> · 滤除 {{ cs.droppedClaims }} 条无出处</template>
                  </template>
                </div>
              </div>
              <span v-if="cs.status === 'reverted'" class="lr-rev-tag">已撤销</span>
              <span v-else-if="isNoopChangeset(cs)" class="lr-rev-tag">暂无需写入</span>
              <button
                v-else
                type="button"
                class="lr-undo"
                :disabled="revertingId === cs.id"
                @click.stop="emit('revertChangeset', cs.id)"
              >{{ revertingId === cs.id ? '撤销中…' : '撤销' }}</button>
            </div>
          </div>

          <div v-else class="tile-empty">
            <div class="tile-empty-title">最近还没有 AI 整理记录</div>
            <div class="tile-empty-sub">随手记或收件箱提炼完成后，这里会保留最近改动并支持一键撤销</div>
          </div>
        </section>

        <!-- ================================================================
             TILE 6 (Bottom Right) · Pending Inbox + Read-Only MCP Bar
             ================================================================ -->
        <section class="wk-tile span-inbox" aria-label="待提炼收藏与外部 AI">
          <div class="tile-head">
            <span class="tile-title">待提炼收藏与外部 AI</span>
            <span class="tile-meta mono">{{ pendingInboxItems.length }} 篇待提炼</span>
          </div>

          <div class="inbox-list">
            <template v-if="topPendingInbox.length > 0">
              <button
                v-for="item in topPendingInbox"
                :key="item.id"
                type="button"
                class="ib-item"
                @click="emit('openInbox', item.id)"
              >
                <div class="ib-main">
                  <div class="ib-title" :title="item.title">{{ item.title }}</div>
                  <div class="ib-sub">
                    {{ item.domain || '本地粘贴' }} · {{ item.highlightCount > 0 ? `已划 ${item.highlightCount} 处重点` : (item.readTime || '待阅读') }}
                  </div>
                </div>
                <span class="ib-go">提炼 →</span>
              </button>
            </template>

            <button
              v-else
              type="button"
              class="ib-empty"
              @click="emit('goInbox')"
            >
              <span class="ib-empty-title">收件箱已清空</span>
              <span class="ib-empty-sub">去收件箱粘贴网址或文章片段 →</span>
            </button>
          </div>

          <div class="mcp-bar">
            <span class="mcp-dot" :class="{ ready: mcpReady }" aria-hidden="true" />
            <div class="mcp-info">
              <strong>{{ mcpReady ? 'MCP 只读服务就绪' : 'MCP 只读服务未就绪' }}</strong>
              <span>
                <template v-if="mcpReady && mcpStatus">
                  已开放 {{ mcpStatus.wikiFolderCount }} 个知识文件夹<template v-if="mcpStatus.rawAllowCount > 0"> · {{ mcpStatus.rawAllowCount }} 个原文目录</template>
                </template>
                <template v-else>前往设置完成文件夹映射后开启</template>
              </span>
            </div>
            <button
              type="button"
              class="btn-mag"
              :style="{ transform: `translate3d(${magX.toFixed(1)}px, ${magY.toFixed(1)}px, 0)` }"
              @pointermove="handleMagMove"
              @pointerleave="resetMag"
              @click="handleMcpAction"
            >
              {{ mcpReady && mcpStatus?.mcpJsonSnippet ? (mcpCopied ? '已复制 ✓' : '复制配置') : '前往设置' }}
            </button>
          </div>
        </section>
      </div>
    </div>

    <!-- ==================================================================
         Right Slide-Over Document & Provenance Drawer
         ================================================================== -->
    <div
      class="ov-drawer-backdrop"
      :class="{ open: drawerOpen }"
      aria-hidden="true"
      @click="closeDrawer"
    />
    <aside
      class="ov-drawer"
      :class="{ open: drawerOpen }"
      role="dialog"
      :aria-hidden="!drawerOpen"
      aria-label="知识页详情与原文出处抽屉"
    >
      <template v-if="drawerCard">
        <div class="drawer-head">
          <span class="drawer-kicker mono">
            {{ drawerCard.code }} · {{ drawerCard.typeLabel || '知识页' }} · {{ drawerCard.folder || '知识库' }}
          </span>
          <button
            type="button"
            class="drawer-close"
            title="关闭 (Esc)"
            aria-label="关闭详情抽屉"
            @click="closeDrawer"
          >✕</button>
        </div>

        <div class="drawer-body">
          <h2>{{ drawerDetail?.title || drawerCard.title }}</h2>
          <p class="drawer-excerpt">{{ drawerBodyExcerpt }}</p>

          <div class="drawer-sec-title">
            原文逐字核验（{{ drawerDetail?.citations.length ?? drawerCard.citationCount }} 处）
          </div>

          <div v-if="drawerLoading" class="drawer-hint">正在读取正文与原文引文…</div>
          <div v-else-if="drawerError" class="drawer-hint warn">{{ drawerError.safeMessage }}</div>

          <div v-else-if="drawerDetail && drawerDetail.citations.length > 0" class="drawer-cites">
            <div
              v-for="cit in drawerDetail.citations"
              :key="cit.id"
              class="drawer-cite-card"
              :class="{ clickable: Boolean(cit.rawPath) }"
              :role="cit.rawPath ? 'button' : undefined"
              :tabindex="cit.rawPath ? 0 : undefined"
              @click="cit.rawPath && (closeDrawer(), emit('openRaw', cit.rawPath))"
              @keydown.enter.prevent="cit.rawPath && (closeDrawer(), emit('openRaw', cit.rawPath))"
            >
              <div class="drawer-cite-quote">“{{ cit.quote }}”</div>
              <div class="drawer-cite-foot">
                <span class="mono">{{ cit.label }}</span>
                <span v-if="cit.rawPath" class="drawer-cite-go">核对原文 →</span>
              </div>
            </div>
          </div>

          <div v-else-if="drawerCard.quote" class="drawer-cites">
            <div
              class="drawer-cite-card"
              :class="{ clickable: Boolean(drawerCard.quote.rawPath) }"
              @click="drawerCard.quote.rawPath && (closeDrawer(), emit('openRaw', drawerCard.quote.rawPath))"
            >
              <div class="drawer-cite-quote">“{{ drawerCard.quote.text }}”</div>
              <div class="drawer-cite-foot">
                <span class="mono">{{ drawerCard.quote.sourceLabel }}</span>
                <span v-if="drawerCard.quote.rawPath" class="drawer-cite-go">核对原文 →</span>
              </div>
            </div>
          </div>

          <div v-else class="drawer-hint">
            该页暂未绑定原文引文，点击下方「打开完整编辑页」可随时补充。
          </div>

          <template v-if="drawerCard.links.length > 0">
            <div class="drawer-sec-title">关联知识页（{{ drawerCard.links.length }}）</div>
            <div class="drawer-links">
              <button
                v-for="link in drawerCard.links"
                :key="link.path"
                type="button"
                class="drawer-link-pill"
                @click="closeDrawer(); emit('openWiki', link.path)"
              >{{ link.title }} →</button>
            </div>
          </template>
        </div>

        <div class="drawer-foot">
          <button
            type="button"
            class="btn-ghost"
            @click="closeDrawer(); emit('askPage', drawerCard)"
          >带这页问 AI</button>
          <button
            type="button"
            class="btn-silver"
            @click="closeDrawer(); emit('openWiki', drawerCard.path)"
          >打开完整编辑页</button>
        </div>
      </template>
    </aside>
  </div>
</template>

<style scoped>
/* ============================================================================
   Obsidian Precision Instrument Theme Tokens (Default: Slate / Obsidian Dark)
   ============================================================================ */
.wk-ov {
  --ov-void: #050507;
  --ov-tile: #0c0d11;
  --ov-tile-top: #111319;
  --ov-well: #15171e;
  --ov-well-hover: #1d2029;
  --ov-border: rgba(255, 255, 255, 0.085);
  --ov-border-strong: rgba(255, 255, 255, 0.18);
  --ov-specular: rgba(255, 255, 255, 0.55);
  --ov-specular-soft: rgba(255, 255, 255, 0.065);
  --ov-inset-shine: inset 0 1px 0 rgba(255, 255, 255, 0.08);
  --ov-ink: #f3f3f6;
  --ov-ink-2: #a5a6b3;
  --ov-ink-3: #636574;
  --ov-amber: #f2be6b;
  --ov-amber-soft: rgba(242, 190, 107, 0.13);
  --ov-mint: #7ee2b8;
  --ov-mint-soft: rgba(126, 226, 184, 0.12);
  --ov-pill-bg: #f3f3f6;
  --ov-pill-ink: #08090c;
  --ov-ambient-glow: rgba(255, 255, 255, 0.065);
  --ov-hm-0: rgba(255, 255, 255, 0.045);
  --ov-hm-1: rgba(255, 255, 255, 0.17);
  --ov-hm-2: rgba(255, 255, 255, 0.36);
  --ov-hm-3: rgba(255, 255, 255, 0.64);
  --ov-hm-4: #f3f3f6;
  --ov-shadow-card: 0 24px 60px rgba(0, 0, 0, 0.72), 0 4px 14px rgba(0, 0, 0, 0.5);
  --ov-backdrop: rgba(0, 0, 0, 0.56);
  --ov-font-ui: var(--font-ui, 'Hanken Grotesk', 'PingFang SC', 'Microsoft YaHei UI', 'Segoe UI', sans-serif);
  --ov-font-serif: 'Noto Serif SC', 'Songti SC', 'STSong', 'Source Han Serif SC', Georgia, serif;
  --ov-font-mono: var(--font-mono, 'JetBrains Mono', Consolas, monospace);

  position: relative;
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  background: var(--ov-void);
  color: var(--ov-ink);
  font-family: var(--ov-font-ui);
}

/* Ceramic Precision Light Theme (Wikra paper theme) */
:global(body[data-theme='paper']) .wk-ov {
  --ov-void: #e9e6de;
  --ov-tile: #f6f4ef;
  --ov-tile-top: #ffffff;
  --ov-well: #ece9e1;
  --ov-well-hover: #e3dfd5;
  --ov-border: rgba(18, 18, 22, 0.09);
  --ov-border-strong: rgba(18, 18, 22, 0.22);
  --ov-specular: rgba(18, 18, 22, 0.34);
  --ov-specular-soft: rgba(18, 18, 22, 0.045);
  --ov-inset-shine: inset 0 1px 0 rgba(255, 255, 255, 0.9);
  --ov-ink: #141417;
  --ov-ink-2: #52514d;
  --ov-ink-3: #838077;
  --ov-amber: #a86408;
  --ov-amber-soft: rgba(168, 100, 8, 0.11);
  --ov-mint: #157a4c;
  --ov-mint-soft: rgba(21, 122, 76, 0.10);
  --ov-pill-bg: #141417;
  --ov-pill-ink: #f8f7f3;
  --ov-ambient-glow: rgba(18, 18, 22, 0.045);
  --ov-hm-0: rgba(18, 18, 22, 0.055);
  --ov-hm-1: rgba(18, 18, 22, 0.19);
  --ov-hm-2: rgba(18, 18, 22, 0.40);
  --ov-hm-3: rgba(18, 18, 22, 0.66);
  --ov-hm-4: #141417;
  --ov-shadow-card: 0 20px 44px rgba(24, 22, 18, 0.14), 0 2px 10px rgba(24, 22, 18, 0.07);
  --ov-backdrop: rgba(18, 18, 22, 0.34);
}

.wk-ov::before {
  content: '';
  position: absolute;
  inset: 0;
  pointer-events: none;
  z-index: 0;
  background: radial-gradient(760px 360px at 50% -40px, var(--ov-ambient-glow), transparent 72%);
}

.wk-ov-scroll {
  position: relative;
  z-index: 1;
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  overflow-x: hidden;
  padding: 16px 20px 20px;
}

.mono {
  font-family: var(--ov-font-mono);
}

.truncate {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

/* ============================================================================
   Initial Loading / Error Centered States
   ============================================================================ */
.ov-state-center {
  min-height: 100%;
  display: grid;
  place-items: center;
  padding: 32px 16px;
}

.ov-state-card {
  width: min(440px, 100%);
  padding: 26px 28px;
  border-radius: 18px;
  border: 1px solid var(--ov-border);
  background: linear-gradient(180deg, var(--ov-tile-top) 0%, var(--ov-tile) 100%);
  box-shadow: var(--ov-inset-shine);
  text-align: center;
}

.ov-state-card h3 {
  margin: 0;
  font-size: 16px;
  font-weight: 600;
  color: var(--ov-ink);
}

.ov-state-card p {
  margin: 8px 0 0;
  font-size: 13px;
  line-height: 1.6;
  color: var(--ov-ink-2);
}

.ov-state-actions {
  margin-top: 18px;
  display: flex;
  justify-content: center;
  gap: 8px;
}

/* ============================================================================
   3x3 Precision Bento Grid & Specular Rim Tiles
   ============================================================================ */
.wk-ov-grid {
  display: grid;
  grid-template-columns: 1.22fr 1fr 0.92fr;
  grid-template-rows: minmax(252px, 1.05fr) minmax(244px, 1fr) minmax(220px, 0.88fr);
  gap: 12px;
  width: 100%;
  max-width: 1460px;
  height: 100%;
  min-height: 730px;
  max-height: 920px;
  margin: 0 auto;
}

.wk-tile {
  position: relative;
  background: linear-gradient(180deg, var(--ov-tile-top) 0%, var(--ov-tile) 100%);
  border: 1px solid var(--ov-border);
  border-radius: 18px;
  padding: 18px 20px;
  display: flex;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
  overflow: hidden;
  box-shadow: var(--ov-inset-shine);
  transition: border-color 0.35s ease, background 0.35s ease;
}

/* 1px cursor-tracking specular rim highlight */
.wk-tile::before {
  content: '';
  position: absolute;
  inset: -1px;
  border-radius: 18px;
  padding: 1px;
  background: radial-gradient(
    360px circle at var(--mx, -500px) var(--my, -500px),
    var(--ov-specular),
    transparent 44%
  );
  -webkit-mask: linear-gradient(#000 0 0) content-box, linear-gradient(#000 0 0);
  -webkit-mask-composite: xor;
  mask-composite: exclude;
  pointer-events: none;
  z-index: 2;
}

.wk-tile::after {
  content: '';
  position: absolute;
  inset: 0;
  border-radius: 18px;
  background: radial-gradient(
    300px circle at var(--mx, -500px) var(--my, -500px),
    var(--ov-specular-soft),
    transparent 55%
  );
  pointer-events: none;
  z-index: 0;
}

.wk-tile > * {
  position: relative;
  z-index: 1;
}

.span-hero {
  grid-column: 1 / 3;
  grid-row: 1 / 3;
}
.span-radar {
  grid-column: 3 / 4;
  grid-row: 1 / 2;
}
.span-wave {
  grid-column: 3 / 4;
  grid-row: 2 / 3;
}
.span-conflict {
  grid-column: 1 / 2;
  grid-row: 3 / 4;
}
.span-ledger {
  grid-column: 2 / 3;
  grid-row: 3 / 4;
}
.span-inbox {
  grid-column: 3 / 4;
  grid-row: 3 / 4;
}

.tile-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 12px;
  flex-shrink: 0;
  min-width: 0;
}

.tile-head-text {
  display: flex;
  align-items: baseline;
  gap: 10px;
  min-width: 0;
  flex-wrap: wrap;
}

.tile-title {
  font-size: 13px;
  font-weight: 600;
  letter-spacing: -0.005em;
  color: var(--ov-ink);
}

.tile-sub {
  font-size: 11px;
  color: var(--ov-ink-3);
}

.tile-meta {
  font-size: 11px;
  color: var(--ov-ink-3);
  flex-shrink: 0;
}

.tile-meta.amber {
  color: var(--ov-amber);
}

.tile-meta-btn {
  border: 0;
  background: transparent;
  padding: 2px 4px;
  border-radius: 6px;
  font-size: 11px;
  font-family: inherit;
  color: var(--ov-ink-3);
  cursor: pointer;
  flex-shrink: 0;
  transition: color 0.16s ease, background 0.16s ease;
}

.tile-meta-btn:hover {
  color: var(--ov-ink);
  background: var(--ov-well);
}

.tile-meta-btn.amber {
  color: var(--ov-amber);
  font-family: var(--ov-font-mono);
}

/* Shared Precision Pill Buttons */
.btn-silver {
  border: 0;
  background: var(--ov-pill-bg);
  color: var(--ov-pill-ink);
  padding: 6px 14px;
  border-radius: 999px;
  font-family: inherit;
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
  transition: opacity 0.18s ease, transform 0.18s cubic-bezier(0.23, 1, 0.32, 1);
}

.btn-silver:hover:not(:disabled) {
  opacity: 0.9;
  transform: translateY(-1px);
}

.btn-silver:disabled {
  opacity: 0.52;
  cursor: not-allowed;
}

.btn-silver.full {
  width: 100%;
  padding: 7px 14px;
  margin-top: 8px;
}

.btn-ghost {
  border: 1px solid var(--ov-border);
  background: transparent;
  color: var(--ov-ink-2);
  padding: 6px 12px;
  border-radius: 999px;
  font-family: inherit;
  font-size: 12px;
  cursor: pointer;
  transition: border-color 0.18s ease, color 0.18s ease, background 0.18s ease;
}

.btn-ghost:hover {
  border-color: var(--ov-border-strong);
  color: var(--ov-ink);
  background: var(--ov-well);
}

.btn-ghost.xs {
  padding: 4px 11px;
  font-size: 11px;
  margin-top: 6px;
}

/* ============================================================================
   TILE 1 · Core Knowledge 3D Cover Flow
   ============================================================================ */
.filter-tabs {
  display: flex;
  gap: 2px;
  background: var(--ov-well);
  border: 1px solid var(--ov-border);
  padding: 2px;
  border-radius: 999px;
  flex-shrink: 0;
}

.ftab {
  border: 0;
  background: transparent;
  color: var(--ov-ink-3);
  font-family: inherit;
  font-size: 11px;
  padding: 3px 9px;
  border-radius: 999px;
  cursor: pointer;
  transition: background 0.18s ease, color 0.18s ease;
}

.ftab:hover {
  color: var(--ov-ink);
}

.ftab.active {
  background: var(--ov-pill-bg);
  color: var(--ov-pill-ink);
  font-weight: 600;
}

.hero-empty {
  flex: 1;
  display: grid;
  place-items: center;
  padding: 18px;
}

.hero-empty-card {
  max-width: 420px;
  padding: 24px 26px;
  border-radius: 16px;
  border: 1px solid var(--ov-border);
  background: var(--ov-well);
  text-align: center;
}

.hero-empty-card.compact {
  max-width: 340px;
  padding: 20px 22px;
}

.hero-empty-kicker {
  display: inline-block;
  font-family: var(--ov-font-mono);
  font-size: 10px;
  letter-spacing: 0.08em;
  color: var(--ov-ink-3);
  margin-bottom: 8px;
}

.hero-empty-card h3 {
  margin: 0;
  font-size: 16px;
  font-weight: 600;
  color: var(--ov-ink);
}

.hero-empty-card p {
  margin: 8px 0 0;
  font-size: 12.5px;
  line-height: 1.65;
  color: var(--ov-ink-2);
}

.hero-empty-actions {
  margin-top: 16px;
  display: flex;
  justify-content: center;
  gap: 8px;
}

.cf-stage {
  position: relative;
  flex: 1;
  min-height: 252px;
  display: flex;
  align-items: center;
  justify-content: center;
  perspective: 1200px;
  overflow: hidden;
  user-select: none;
}

.cf-card {
  position: absolute;
  width: min(352px, 84%);
  height: 230px;
  border-radius: 16px;
  padding: 20px 22px;
  background: linear-gradient(165deg, var(--ov-tile-top) 0%, var(--ov-tile) 100%);
  border: 1px solid var(--ov-border);
  box-shadow: var(--ov-shadow-card), var(--ov-inset-shine);
  display: flex;
  flex-direction: column;
  cursor: pointer;
  transform-style: preserve-3d;
  transition:
    transform 0.56s cubic-bezier(0.23, 1, 0.32, 1),
    opacity 0.45s cubic-bezier(0.23, 1, 0.32, 1),
    filter 0.45s ease,
    border-color 0.25s ease;
  will-change: transform, opacity;
  outline: none;
}

.cf-card.is-center {
  border-color: var(--ov-border-strong);
  cursor: pointer;
}

.cf-card.is-center.is-tilting {
  transition:
    transform 0.08s linear,
    opacity 0.45s cubic-bezier(0.23, 1, 0.32, 1),
    filter 0.45s ease,
    border-color 0.25s ease;
}

.cf-card.is-center.is-conflict {
  border-color: rgba(242, 190, 107, 0.42);
}

.cf-card:focus-visible {
  box-shadow: var(--ov-shadow-card), 0 0 0 2px var(--ov-border-strong);
}

.cf-card-sheen {
  position: absolute;
  inset: 0;
  border-radius: 16px;
  pointer-events: none;
  background: radial-gradient(
    240px circle at var(--cx, 50%) var(--cy, 50%),
    rgba(255, 255, 255, 0.09),
    transparent 62%
  );
  opacity: 0;
  transition: opacity 0.25s ease;
}

:global(body[data-theme='paper']) .cf-card-sheen {
  background: radial-gradient(
    240px circle at var(--cx, 50%) var(--cy, 50%),
    rgba(18, 18, 22, 0.06),
    transparent 62%
  );
}

.cf-card.is-center:hover .cf-card-sheen {
  opacity: 1;
}

.cf-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 10px;
}

.cf-tag {
  font-family: var(--ov-font-mono);
  font-size: 10.5px;
  letter-spacing: 0.03em;
  color: var(--ov-ink-2);
  padding: 2px 8px;
  border-radius: 999px;
  background: var(--ov-well);
  border: 1px solid var(--ov-border);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.cf-tag.is-conflict {
  color: var(--ov-amber);
  background: var(--ov-amber-soft);
  border-color: rgba(242, 190, 107, 0.34);
}

.cf-cite {
  font-family: var(--ov-font-mono);
  font-size: 11px;
  color: var(--ov-ink-3);
  flex-shrink: 0;
}

.cf-card h3 {
  margin: 0 0 8px;
  font-size: 17px;
  font-weight: 600;
  line-height: 1.32;
  letter-spacing: -0.02em;
  color: var(--ov-ink);
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
}

.cf-desc {
  margin: 0;
  font-size: 12.5px;
  line-height: 1.62;
  color: var(--ov-ink-2);
  display: -webkit-box;
  -webkit-line-clamp: 3;
  -webkit-box-orient: vertical;
  overflow: hidden;
}

.cf-foot {
  margin-top: auto;
  padding-top: 10px;
  border-top: 1px solid var(--ov-border);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  font-size: 11px;
  color: var(--ov-ink-3);
}

.cf-open-hint {
  color: var(--ov-ink-2);
  font-weight: 500;
  opacity: 0;
  transition: opacity 0.22s ease;
}

.cf-open-hint.is-conflict {
  color: var(--ov-amber);
}

.cf-card.is-center .cf-open-hint {
  opacity: 1;
}

/* Verbatim Quote Strip */
.quote-strip {
  margin-top: 10px;
  padding: 10px 14px;
  border-radius: 12px;
  background: var(--ov-well);
  border: 1px solid var(--ov-border);
  display: flex;
  align-items: center;
  min-height: 44px;
  overflow: hidden;
}

.quote-reveal {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  min-width: 0;
  animation: ovTextReveal 0.36s cubic-bezier(0.23, 1, 0.32, 1);
}

/* One-shot entrance on card change (NOT infinite) */
@keyframes ovTextReveal {
  from {
    opacity: 0;
    transform: translateY(4px);
  }
  to {
    opacity: 1;
    transform: translateY(0);
  }
}

.quote-badge {
  flex-shrink: 0;
  font-size: 10.5px;
  font-weight: 500;
  color: var(--ov-mint);
  background: var(--ov-mint-soft);
  padding: 2px 8px;
  border-radius: 999px;
  letter-spacing: 0.01em;
}

.quote-badge.soft {
  color: var(--ov-ink-2);
  background: var(--ov-tile-top);
  border: 1px solid var(--ov-border);
}

.quote-badge.muted {
  color: var(--ov-ink-3);
  background: transparent;
  border: 1px solid var(--ov-border);
}

.quote-text {
  font-family: var(--ov-font-serif);
  font-size: 12.5px;
  color: var(--ov-ink);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  flex: 1;
  min-width: 0;
}

.quote-src {
  flex-shrink: 0;
  font-family: var(--ov-font-mono);
  font-size: 10.5px;
  color: var(--ov-ink-3);
  max-width: 190px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.quote-src.is-link {
  border: 0;
  background: transparent;
  padding: 2px 5px;
  border-radius: 5px;
  cursor: pointer;
  transition: color 0.16s ease, background 0.16s ease;
}

.quote-src.is-link:hover {
  color: var(--ov-ink);
  background: var(--ov-well-hover);
}

.quote-fallback {
  border: 0;
  background: transparent;
  padding: 0;
  font-family: inherit;
  font-size: 12px;
  color: var(--ov-ink-3);
  cursor: pointer;
  text-align: left;
  transition: color 0.16s ease;
}

.quote-fallback:hover {
  color: var(--ov-ink);
}

/* Scrub Controls */
.cf-controls {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin-top: 10px;
  flex-shrink: 0;
}

.scrub-group {
  display: flex;
  align-items: center;
  gap: 10px;
  min-width: 0;
}

.notch-track {
  display: flex;
  align-items: center;
  gap: 5px;
  height: 22px;
  padding: 0 2px;
  overflow: hidden;
}

.notch {
  width: 2px;
  height: 8px;
  border-radius: 2px;
  border: 0;
  padding: 0;
  background: var(--ov-ink-3);
  opacity: 0.45;
  cursor: pointer;
  transition:
    height 0.28s cubic-bezier(0.23, 1, 0.32, 1),
    width 0.28s cubic-bezier(0.23, 1, 0.32, 1),
    background 0.2s ease,
    opacity 0.2s ease;
}

.notch.has-conflict {
  background: var(--ov-amber);
  opacity: 0.75;
}

.notch:hover {
  opacity: 0.85;
  height: 12px;
}

.notch.active {
  height: 18px;
  width: 3px;
  background: var(--ov-ink);
  opacity: 1;
}

.notch.active.has-conflict {
  background: var(--ov-amber);
}

.arrow-btns {
  display: flex;
  gap: 4px;
}

.arrow-btn {
  width: 26px;
  height: 26px;
  border-radius: 50%;
  border: 1px solid var(--ov-border);
  background: var(--ov-well);
  color: var(--ov-ink-2);
  display: grid;
  place-items: center;
  cursor: pointer;
  font-size: 12px;
  transition: background 0.16s ease, color 0.16s ease, border-color 0.16s ease;
}

.arrow-btn:hover:not(:disabled) {
  background: var(--ov-well-hover);
  color: var(--ov-ink);
  border-color: var(--ov-border-strong);
}

.arrow-btn:disabled {
  opacity: 0.34;
  cursor: default;
}

.cf-actions {
  display: flex;
  gap: 8px;
  flex-shrink: 0;
}

/* ============================================================================
   TILE 2 · Provenance & Linked Lineage Radar
   ============================================================================ */
.lineage-cols-hdr {
  display: grid;
  grid-template-columns: 1fr 68px 1fr;
  font-size: 10px;
  font-family: var(--ov-font-mono);
  color: var(--ov-ink-3);
  letter-spacing: 0.03em;
  margin-bottom: 6px;
  flex-shrink: 0;
}

.lineage-cols-hdr .hdr-mid {
  text-align: center;
}

.lineage-cols-hdr .hdr-right {
  text-align: right;
}

.lineage-stage {
  position: relative;
  flex: 1;
  min-height: 152px;
  display: grid;
  grid-template-columns: 1fr 68px 1fr;
  align-items: center;
  gap: 4px;
}

.lineage-svg {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  pointer-events: none;
  overflow: visible;
}

.ln-wire {
  fill: none;
  stroke: var(--ov-ink-3);
  stroke-width: 1;
  opacity: 0.36;
  transition: stroke 0.2s ease, opacity 0.2s ease, stroke-width 0.2s ease;
}

.ln-wire.conflict {
  stroke: var(--ov-amber);
  opacity: 0.56;
}

.ln-wire.lit {
  stroke: var(--ov-ink);
  stroke-width: 1.5;
  opacity: 0.94;
}

.ln-pin {
  fill: var(--ov-ink-2);
  opacity: 0.5;
  transition: fill 0.2s ease, opacity 0.2s ease;
}

.ln-pin.lit {
  fill: var(--ov-ink);
  opacity: 1;
}

.ln-col {
  display: flex;
  flex-direction: column;
  gap: 7px;
  z-index: 2;
  min-width: 0;
}

.ln-node {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  width: 100%;
  padding: 6px 9px;
  border-radius: 9px;
  background: var(--ov-well);
  border: 1px solid var(--ov-border);
  color: var(--ov-ink-2);
  font-family: inherit;
  font-size: 11px;
  cursor: pointer;
  text-align: left;
  transition: border-color 0.2s ease, background 0.2s ease, color 0.2s ease;
}

.ln-node:hover {
  border-color: var(--ov-border-strong);
  background: var(--ov-well-hover);
  color: var(--ov-ink);
}

.ln-name {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  min-width: 0;
  flex: 1;
}

.ln-kind {
  font-family: var(--ov-font-mono);
  font-size: 9.5px;
  color: var(--ov-ink-3);
  flex-shrink: 0;
}

.ln-empty {
  padding: 10px 8px;
  border-radius: 9px;
  border: 1px dashed var(--ov-border);
  font-size: 10.5px;
  color: var(--ov-ink-3);
  text-align: center;
}

.ln-center {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  z-index: 2;
}

.ln-hub {
  width: 58px;
  height: 58px;
  border-radius: 50%;
  background: linear-gradient(180deg, var(--ov-tile-top), var(--ov-well));
  border: 1px solid var(--ov-border-strong);
  box-shadow: var(--ov-inset-shine), 0 0 0 6px var(--ov-specular-soft);
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  transition: border-color 0.25s ease, box-shadow 0.25s ease;
}

.ln-hub.has-conflict {
  border-color: var(--ov-amber);
  box-shadow: var(--ov-inset-shine), 0 0 0 6px var(--ov-amber-soft);
}

.ln-hub-num {
  font-family: var(--ov-font-mono);
  font-size: 15px;
  font-weight: 600;
  color: var(--ov-ink);
  line-height: 1;
}

.ln-hub-lbl {
  font-size: 9.5px;
  color: var(--ov-ink-3);
  margin-top: 3px;
}

.lineage-foot {
  margin-top: 8px;
  padding-top: 8px;
  border-top: 1px solid var(--ov-border);
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 11px;
  color: var(--ov-ink-3);
  flex-shrink: 0;
}

/* ============================================================================
   TILE 3 · 18-Week Compile Heatmap
   ============================================================================ */
.hm-readout {
  display: flex;
  align-items: flex-end;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 10px;
  flex-shrink: 0;
}

.hm-readout-left {
  min-width: 0;
}

.hm-date {
  font-size: 10.5px;
  color: var(--ov-ink-3);
  margin-bottom: 2px;
}

.hm-metric {
  display: flex;
  align-items: baseline;
  gap: 7px;
  flex-wrap: wrap;
}

.hm-big {
  font-size: 24px;
  font-weight: 600;
  line-height: 1;
  letter-spacing: -0.04em;
  color: var(--ov-ink);
}

.hm-unit {
  font-size: 11.5px;
  color: var(--ov-ink-2);
}

.hm-sub {
  font-size: 10.5px;
  color: var(--ov-ink-3);
  text-align: right;
  line-height: 1.45;
  flex-shrink: 0;
}

.hm-wrap {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  justify-content: center;
  gap: 5px;
}

.hm-months {
  display: grid;
  gap: 3px;
  padding-left: 16px;
}

.hm-month-lbl {
  font-family: var(--ov-font-mono);
  font-size: 9.5px;
  color: var(--ov-ink-3);
  white-space: nowrap;
  overflow: visible;
}

.hm-grid-body {
  display: flex;
  align-items: stretch;
  gap: 5px;
}

.hm-weekdays {
  display: grid;
  grid-template-rows: repeat(7, 1fr);
  gap: 3px;
  width: 11px;
  font-size: 9px;
  color: var(--ov-ink-3);
  align-items: center;
  justify-items: center;
  flex-shrink: 0;
}

.hm-cells {
  flex: 1;
  display: grid;
  grid-template-rows: repeat(7, 1fr);
  grid-auto-flow: column;
  gap: 3px;
}

.hm-cell {
  aspect-ratio: 1 / 1;
  width: 100%;
  border-radius: 3px;
  border: 0;
  padding: 0;
  background: var(--ov-hm-0);
  cursor: pointer;
  transition: transform 0.14s ease, box-shadow 0.14s ease, background 0.14s ease;
}

.hm-cell[data-lv='1'] {
  background: var(--ov-hm-1);
}
.hm-cell[data-lv='2'] {
  background: var(--ov-hm-2);
}
.hm-cell[data-lv='3'] {
  background: var(--ov-hm-3);
}
.hm-cell[data-lv='4'] {
  background: var(--ov-hm-4);
}

.hm-cell.is-future {
  opacity: 0.22;
  pointer-events: none;
  cursor: default;
}

.hm-cell.is-today {
  box-shadow: 0 0 0 1px var(--ov-amber);
}

.hm-cell:not(.is-future):hover,
.hm-cell.is-active {
  transform: scale(1.22);
  box-shadow: 0 0 0 1.5px var(--ov-ink);
  z-index: 2;
}

.hm-foot {
  margin-top: 8px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  font-size: 10.5px;
  color: var(--ov-ink-3);
  flex-shrink: 0;
}

.hm-foot-note {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  min-width: 0;
}

.hm-legend {
  display: flex;
  align-items: center;
  gap: 3px;
  flex-shrink: 0;
}

.hm-swatch {
  width: 8px;
  height: 8px;
  border-radius: 2px;
  display: inline-block;
  background: var(--ov-hm-0);
}

.hm-swatch[data-lv='1'] { background: var(--ov-hm-1); }
.hm-swatch[data-lv='2'] { background: var(--ov-hm-2); }
.hm-swatch[data-lv='3'] { background: var(--ov-hm-3); }
.hm-swatch[data-lv='4'] { background: var(--ov-hm-4); }

/* ============================================================================
   TILE 4 · Conflict Arbitration ↔ Static Concentric Health Rings
   ============================================================================ */
.cf-claims {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 8px;
  flex: 1;
  min-height: 0;
}

.claim-box {
  padding: 9px 11px;
  border-radius: 11px;
  background: var(--ov-well);
  border: 1px solid var(--ov-border);
  display: flex;
  flex-direction: column;
  min-width: 0;
  overflow: hidden;
}

.claim-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  margin-bottom: 5px;
}

.claim-head strong {
  font-size: 10.5px;
  font-weight: 600;
  color: var(--ov-ink-3);
  flex-shrink: 0;
}

.claim-src {
  font-size: 9.5px;
  color: var(--ov-ink-3);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.claim-box p {
  margin: 0;
  font-size: 11.5px;
  line-height: 1.5;
  color: var(--ov-ink-2);
  display: -webkit-box;
  -webkit-line-clamp: 3;
  -webkit-box-orient: vertical;
  overflow: hidden;
}

.seg-ctrl {
  position: relative;
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  background: var(--ov-well);
  border: 1px solid var(--ov-border);
  border-radius: 999px;
  padding: 2px;
  margin-top: 10px;
  flex-shrink: 0;
}

.seg-thumb {
  position: absolute;
  top: 2px;
  bottom: 2px;
  left: 2px;
  width: calc((100% - 4px) / 3);
  border-radius: 999px;
  background: var(--ov-pill-bg);
  transition: transform 0.34s cubic-bezier(0.23, 1, 0.32, 1);
  pointer-events: none;
}

.seg-opt {
  position: relative;
  z-index: 1;
  border: 0;
  background: transparent;
  padding: 5px 4px;
  font-family: inherit;
  font-size: 11px;
  color: var(--ov-ink-2);
  cursor: pointer;
  transition: color 0.22s ease;
}

.seg-opt.active {
  color: var(--ov-pill-ink);
  font-weight: 600;
}

.seg-opt:disabled {
  cursor: not-allowed;
}

/* Static Concentric Health Rings (Strictly ZERO idle animations) */
.health-wrap {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  text-align: center;
  gap: 5px;
}

.static-ring {
  position: relative;
  width: 82px;
  height: 82px;
  display: grid;
  place-items: center;
  margin-bottom: 4px;
}

.sr-ring {
  position: absolute;
  border-radius: 50%;
  border: 1px solid var(--ov-mint);
}

.static-ring.warn .sr-ring {
  border-color: var(--ov-amber);
}

.sr-outer {
  inset: 0;
  opacity: 0.18;
}

.sr-mid {
  inset: 12px;
  opacity: 0.34;
}

.sr-inner {
  inset: 23px;
  opacity: 0.56;
}

.sr-core {
  width: 34px;
  height: 34px;
  border-radius: 50%;
  background: var(--ov-mint-soft);
  border: 1px solid var(--ov-mint);
  color: var(--ov-mint);
  display: grid;
  place-items: center;
}

.static-ring.warn .sr-core {
  background: var(--ov-amber-soft);
  border-color: var(--ov-amber);
  color: var(--ov-amber);
}

.health-title {
  font-size: 13px;
  font-weight: 500;
  color: var(--ov-ink);
}

.health-sub {
  font-size: 11px;
  color: var(--ov-ink-3);
}

/* ============================================================================
   TILE 5 · Recent Changesets Ledger
   ============================================================================ */
.ledger-list {
  display: flex;
  flex-direction: column;
  gap: 6px;
  flex: 1;
  min-height: 0;
}

.ledger-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 9px 11px;
  border-radius: 11px;
  background: var(--ov-well);
  border: 1px solid transparent;
  cursor: pointer;
  transition: background 0.18s ease, border-color 0.18s ease, opacity 0.2s ease;
}

.ledger-row:hover {
  background: var(--ov-well-hover);
  border-color: var(--ov-border);
}

.ledger-row.reverted {
  opacity: 0.52;
}

.lr-main {
  min-width: 0;
  flex: 1;
}

.lr-title {
  font-size: 12px;
  font-weight: 500;
  color: var(--ov-ink);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.ledger-row.reverted .lr-title {
  text-decoration: line-through;
}

.lr-meta {
  margin-top: 2px;
  font-size: 10.5px;
  color: var(--ov-ink-3);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.lr-undo {
  flex-shrink: 0;
  border: 1px solid var(--ov-border);
  background: transparent;
  color: var(--ov-ink-2);
  padding: 3px 9px;
  border-radius: 999px;
  font-family: inherit;
  font-size: 11px;
  cursor: pointer;
  transition: border-color 0.16s ease, color 0.16s ease, background 0.16s ease;
}

.lr-undo:hover:not(:disabled) {
  border-color: var(--ov-border-strong);
  color: var(--ov-ink);
  background: var(--ov-tile-top);
}

.lr-undo:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.lr-rev-tag {
  flex-shrink: 0;
  font-size: 10.5px;
  color: var(--ov-ink-3);
  padding: 2px 6px;
}

.tile-empty {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  text-align: center;
  padding: 12px;
  gap: 5px;
}

.tile-empty-title {
  font-size: 12.5px;
  font-weight: 500;
  color: var(--ov-ink-2);
}

.tile-empty-sub {
  font-size: 11px;
  line-height: 1.55;
  color: var(--ov-ink-3);
  max-width: 240px;
}

/* ============================================================================
   TILE 6 · Pending Inbox & Static MCP Bar
   ============================================================================ */
.inbox-list {
  display: flex;
  flex-direction: column;
  gap: 6px;
  flex: 1;
  min-height: 0;
}

.ib-item {
  width: 100%;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 8px 10px;
  border-radius: 10px;
  background: var(--ov-well);
  border: 1px solid transparent;
  font-family: inherit;
  text-align: left;
  cursor: pointer;
  transition: background 0.18s ease, border-color 0.18s ease;
}

.ib-item:hover {
  background: var(--ov-well-hover);
  border-color: var(--ov-border);
}

.ib-main {
  min-width: 0;
  flex: 1;
}

.ib-title {
  font-size: 12px;
  font-weight: 500;
  color: var(--ov-ink);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.ib-sub {
  margin-top: 2px;
  font-size: 10.5px;
  color: var(--ov-ink-3);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.ib-go {
  flex-shrink: 0;
  font-size: 11px;
  color: var(--ov-ink-2);
  font-weight: 500;
}

.ib-empty {
  flex: 1;
  width: 100%;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 4px;
  padding: 12px;
  border-radius: 11px;
  border: 1px dashed var(--ov-border);
  background: transparent;
  font-family: inherit;
  cursor: pointer;
  transition: border-color 0.18s ease, background 0.18s ease;
}

.ib-empty:hover {
  border-color: var(--ov-border-strong);
  background: var(--ov-well);
}

.ib-empty-title {
  font-size: 12px;
  font-weight: 500;
  color: var(--ov-ink-2);
}

.ib-empty-sub {
  font-size: 11px;
  color: var(--ov-ink-3);
}

.mcp-bar {
  margin-top: 10px;
  padding: 9px 11px;
  border-radius: 11px;
  background: var(--ov-well);
  border: 1px solid var(--ov-border);
  display: flex;
  align-items: center;
  gap: 9px;
  flex-shrink: 0;
}

/* Strictly STATIC status orb */
.mcp-dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--ov-amber);
  flex-shrink: 0;
}

.mcp-dot.ready {
  background: var(--ov-mint);
}

.mcp-info {
  min-width: 0;
  flex: 1;
}

.mcp-info strong {
  display: block;
  font-size: 11.5px;
  font-weight: 500;
  color: var(--ov-ink);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.mcp-info span {
  display: block;
  margin-top: 1px;
  font-size: 10.5px;
  color: var(--ov-ink-3);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.btn-mag {
  flex-shrink: 0;
  border: 1px solid var(--ov-border-strong);
  background: var(--ov-tile-top);
  color: var(--ov-ink);
  padding: 5px 11px;
  border-radius: 999px;
  font-family: inherit;
  font-size: 11px;
  font-weight: 500;
  cursor: pointer;
  transition: transform 0.22s cubic-bezier(0.23, 1, 0.32, 1), background 0.16s ease, border-color 0.16s ease;
}

.btn-mag:hover {
  background: var(--ov-well-hover);
}

/* ============================================================================
   Right Slide-Over Document & Provenance Drawer
   ============================================================================ */
.ov-drawer-backdrop {
  position: absolute;
  inset: 0;
  z-index: 30;
  background: var(--ov-backdrop);
  backdrop-filter: blur(4px);
  opacity: 0;
  pointer-events: none;
  transition: opacity 0.28s ease;
}

.ov-drawer-backdrop.open {
  opacity: 1;
  pointer-events: auto;
}

.ov-drawer {
  position: absolute;
  top: 0;
  right: 0;
  bottom: 0;
  width: min(460px, 92%);
  z-index: 31;
  background: var(--ov-tile);
  border-left: 1px solid var(--ov-border-strong);
  box-shadow: -20px 0 56px rgba(0, 0, 0, 0.45);
  display: flex;
  flex-direction: column;
  transform: translateX(100%);
  transition: transform 0.4s cubic-bezier(0.23, 1, 0.32, 1);
}

.ov-drawer.open {
  transform: translateX(0);
}

.drawer-head {
  padding: 16px 20px;
  border-bottom: 1px solid var(--ov-border);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  flex-shrink: 0;
}

.drawer-kicker {
  font-size: 11px;
  color: var(--ov-ink-3);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.drawer-close {
  width: 28px;
  height: 28px;
  border-radius: 50%;
  border: 1px solid var(--ov-border);
  background: var(--ov-well);
  color: var(--ov-ink-2);
  cursor: pointer;
  display: grid;
  place-items: center;
  flex-shrink: 0;
  transition: background 0.16s ease, color 0.16s ease;
}

.drawer-close:hover {
  background: var(--ov-well-hover);
  color: var(--ov-ink);
}

.drawer-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 20px 22px;
}

.drawer-body h2 {
  margin: 0 0 12px;
  font-size: 19px;
  font-weight: 600;
  line-height: 1.35;
  letter-spacing: -0.02em;
  color: var(--ov-ink);
}

.drawer-excerpt {
  margin: 0 0 20px;
  font-size: 13px;
  line-height: 1.75;
  color: var(--ov-ink-2);
}

.drawer-sec-title {
  font-size: 11px;
  font-weight: 600;
  letter-spacing: 0.04em;
  color: var(--ov-ink-3);
  margin: 18px 0 10px;
}

.drawer-hint {
  padding: 11px 13px;
  border-radius: 10px;
  background: var(--ov-well);
  border: 1px solid var(--ov-border);
  font-size: 12px;
  color: var(--ov-ink-3);
  line-height: 1.6;
}

.drawer-hint.warn {
  color: var(--ov-amber);
  border-color: rgba(242, 190, 107, 0.3);
}

.drawer-cites {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.drawer-cite-card {
  padding: 12px 14px;
  border-radius: 11px;
  background: var(--ov-well);
  border: 1px solid var(--ov-border);
  border-left: 2px solid var(--ov-mint);
  transition: border-color 0.18s ease, background 0.18s ease;
}

.drawer-cite-card.clickable {
  cursor: pointer;
}

.drawer-cite-card.clickable:hover {
  background: var(--ov-well-hover);
  border-color: var(--ov-border-strong);
  border-left-color: var(--ov-mint);
}

.drawer-cite-quote {
  font-family: var(--ov-font-serif);
  font-size: 13px;
  line-height: 1.65;
  color: var(--ov-ink);
}

.drawer-cite-foot {
  margin-top: 8px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  font-size: 10.5px;
  color: var(--ov-ink-3);
}

.drawer-cite-go {
  color: var(--ov-mint);
  font-weight: 500;
}

.drawer-links {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.drawer-link-pill {
  border: 1px solid var(--ov-border);
  background: var(--ov-well);
  color: var(--ov-ink-2);
  padding: 5px 10px;
  border-radius: 999px;
  font-family: inherit;
  font-size: 11.5px;
  cursor: pointer;
  transition: border-color 0.16s ease, color 0.16s ease, background 0.16s ease;
}

.drawer-link-pill:hover {
  border-color: var(--ov-border-strong);
  color: var(--ov-ink);
  background: var(--ov-well-hover);
}

.drawer-foot {
  padding: 14px 20px;
  border-top: 1px solid var(--ov-border);
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 8px;
  flex-shrink: 0;
}

/* ============================================================================
   Responsive Breakpoints
   ============================================================================ */
@media (max-width: 1120px) {
  .wk-ov-grid {
    grid-template-columns: 1fr 1fr;
    grid-template-rows: auto;
    min-height: auto;
  }

  .span-hero {
    grid-column: 1 / 3;
    grid-row: auto;
    min-height: 440px;
  }
  .span-radar {
    grid-column: 1 / 2;
    grid-row: auto;
    min-height: 256px;
  }
  .span-wave {
    grid-column: 2 / 3;
    grid-row: auto;
    min-height: 256px;
  }
  .span-conflict {
    grid-column: 1 / 2;
    grid-row: auto;
    min-height: 232px;
  }
  .span-ledger {
    grid-column: 2 / 3;
    grid-row: auto;
    min-height: 232px;
  }
  .span-inbox {
    grid-column: 1 / 3;
    grid-row: auto;
    min-height: 210px;
  }
}

@media (max-width: 760px) {
  .wk-ov-scroll {
    padding: 12px;
  }

  .wk-ov-grid {
    grid-template-columns: 1fr;
  }

  .span-hero,
  .span-radar,
  .span-wave,
  .span-conflict,
  .span-ledger,
  .span-inbox {
    grid-column: auto;
    grid-row: auto;
  }

  .cf-claims {
    grid-template-columns: 1fr;
  }
}
</style>
