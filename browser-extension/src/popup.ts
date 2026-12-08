import {
  buildSafeMarkdownFilename,
  formatObsidianClipMarkdown,
  generateRequestId,
} from './markdown'
import {
  type ActiveClipJob,
  type BackgroundMessage,
  type ClipRequestPayload,
  type ClipScope,
  type ExtractionResult,
  type HealthResult,
  type PairPollResponse,
  type PairStartResponse,
  type PendingPairSession,
  type PublicExtensionConfig,
  type SendClipResponse,
  type ThemePreference,
} from './types'

const MAX_CLIP_BYTES = 2 * 1024 * 1024

function byId<T extends HTMLElement>(id: string): T {
  const el = document.getElementById(id)
  if (!el) throw new Error(`Missing element #${id}`)
  return el as T
}

function sendBg<T>(msg: BackgroundMessage): Promise<T> {
  return chrome.runtime.sendMessage(msg) as Promise<T>
}

// DOM refs
const connPill = byId<HTMLSpanElement>('conn-pill')
const themeBtn = byId<HTMLButtonElement>('theme-btn')
const settingsBtn = byId<HTMLButtonElement>('settings-btn')
const vaultStrip = byId<HTMLDivElement>('vault-strip')
const vaultLabel = byId<HTMLElement>('vault-label')

const viewLoading = byId<HTMLDivElement>('view-loading')
const viewSettings = byId<HTMLElement>('view-settings')
const viewPair = byId<HTMLElement>('view-pair')
const viewWaking = byId<HTMLElement>('view-waking')
const viewClip = byId<HTMLElement>('view-clip')

// Settings controls
const settingsCloseBtn = byId<HTMLButtonElement>('settings-close-btn')
const cfgPort = byId<HTMLInputElement>('cfg-port')
const cfgSavePortBtn = byId<HTMLButtonElement>('cfg-save-port-btn')
const cfgSilentDefault = byId<HTMLInputElement>('cfg-silent-default')
const cfgTokenStatus = byId<HTMLSpanElement>('cfg-token-status')
const cfgRepairBtn = byId<HTMLButtonElement>('cfg-repair-btn')
const cfgDisconnectBtn = byId<HTMLButtonElement>('cfg-disconnect-btn')
const cfgFeedback = byId<HTMLParagraphElement>('cfg-feedback')

// Pair controls
const pairIdle = byId<HTMLDivElement>('pair-idle')
const pairWaiting = byId<HTMLDivElement>('pair-waiting')
const pairPort = byId<HTMLInputElement>('pair-port')
const pairStartBtn = byId<HTMLButtonElement>('pair-start-btn')
const pairError = byId<HTMLParagraphElement>('pair-error')
const manualTokenInput = byId<HTMLInputElement>('manual-token-input')
const manualTokenSaveBtn = byId<HTMLButtonElement>('manual-token-save-btn')
const pairCodeDisplay = byId<HTMLDivElement>('pair-code-display')
const pairCountdown = byId<HTMLSpanElement>('pair-countdown')
const pairCancelBtn = byId<HTMLButtonElement>('pair-cancel-btn')

// Waking controls
const wakeStep1 = byId<HTMLLIElement>('wake-step-1')
const wakeStep2 = byId<HTMLLIElement>('wake-step-2')
const wakeStep3 = byId<HTMLLIElement>('wake-step-3')
const wakeCancelBtn = byId<HTMLButtonElement>('wake-cancel-btn')

// Clip controls
const clipBanner = byId<HTMLDivElement>('clip-banner')
const scopeRow = byId<HTMLDivElement>('scope-row')
const scopeFullBtn = byId<HTMLButtonElement>('scope-full')
const scopeSelectionBtn = byId<HTMLButtonElement>('scope-selection')
const wordCountChip = byId<HTMLSpanElement>('word-count-chip')
const selectionPreviewBox = byId<HTMLDivElement>('selection-preview-box')
const selectionPreviewText = byId<HTMLParagraphElement>('selection-preview-text')
const restrictedBox = byId<HTMLDivElement>('restricted-box')
const restrictedMsg = byId<HTMLParagraphElement>('restricted-msg')
const manualBodyInput = byId<HTMLTextAreaElement>('manual-body-input')
const clipTitleInput = byId<HTMLInputElement>('clip-title')
const tagChipsEl = byId<HTMLDivElement>('tag-chips')
const tagInput = byId<HTMLInputElement>('tag-input')
const noteToggleBtn = byId<HTMLButtonElement>('note-toggle-btn')
const clipNoteInput = byId<HTMLTextAreaElement>('clip-note')
const clipSubmitBtn = byId<HTMLButtonElement>('clip-submit-btn')
const clipSubmitLabel = byId<HTMLSpanElement>('clip-submit-label')
const clipSilentCheck = byId<HTMLInputElement>('clip-silent-check')
const copyMdBtn = byId<HTMLButtonElement>('copy-md-btn')
const downloadMdBtn = byId<HTMLButtonElement>('download-md-btn')
const resultBox = byId<HTMLDivElement>('result-box')
const resultText = byId<HTMLParagraphElement>('result-text')
const resultActions = byId<HTMLDivElement>('result-actions')

// State
let config: PublicExtensionConfig = {
  port: 39812,
  hasToken: false,
  theme: 'auto',
  defaultTags: ['clippings'],
  silentByDefault: false,
}
let health: HealthResult = {
  reachable: false,
  paired: false,
  workspaceOpen: false,
  boundPort: null,
  vaultName: null,
  vaultRoot: null,
  clipsDir: null,
}
let extraction: ExtractionResult | null = null
let activeScope: ClipScope = 'full'
let tags: string[] = ['clippings']
let currentRequestId: string | null = null
let activeJobRequestId: string | null = null
let failedRetryPayload: ClipRequestPayload | null = null
let submitting = false
let pairPollTimer: number | undefined
let pairDeadline = 0
let settingsVisible = false
let forcePairView = false

function applyTheme(pref: ThemePreference) {
  let effective: 'slate' | 'paper' = 'slate'
  if (pref === 'paper') effective = 'paper'
  else if (pref === 'slate') effective = 'slate'
  else effective = window.matchMedia('(prefers-color-scheme: light)').matches ? 'paper' : 'slate'
  document.documentElement.setAttribute('data-theme', effective)
}

function showOnlyView(view: 'loading' | 'settings' | 'pair' | 'waking' | 'clip') {
  viewLoading.classList.toggle('hidden', view !== 'loading')
  viewSettings.classList.toggle('hidden', view !== 'settings')
  viewPair.classList.toggle('hidden', view !== 'pair')
  viewWaking.classList.toggle('hidden', view !== 'waking')
  viewClip.classList.toggle('hidden', view !== 'clip')
}

function renderConnectionStatus() {
  if (health.reachable && health.paired) {
    connPill.textContent = `已连接 · ${health.boundPort ?? config.port}`
    connPill.className = 'pill ok'
    if (health.workspaceOpen && health.vaultName) {
      vaultLabel.textContent = `${health.vaultName} / ${health.clipsDir || 'raw/clips'}/`
      vaultStrip.classList.remove('hidden')
    } else {
      vaultLabel.textContent = 'Wikra 尚未打开知识库'
      vaultStrip.classList.remove('hidden')
    }
  } else if (health.reachable && !health.paired) {
    connPill.textContent = '未配对'
    connPill.className = 'pill warn'
    vaultStrip.classList.add('hidden')
  } else if (config.hasToken) {
    connPill.textContent = 'Wikra 未运行'
    connPill.className = 'pill warn'
    vaultStrip.classList.add('hidden')
  } else {
    connPill.textContent = '未连接'
    connPill.className = 'pill'
    vaultStrip.classList.add('hidden')
  }

  cfgTokenStatus.textContent = config.hasToken
    ? health.paired
      ? '已配对且有效'
      : health.reachable
        ? '密钥已失效，请重新配对'
        : '已保存配对密钥（Wikra 离线）'
    : '尚未配对'
}

function renderTags() {
  tagChipsEl.innerHTML = ''
  for (const tag of tags) {
    const chip = document.createElement('span')
    chip.className = 'tag-chip'
    const label = document.createElement('span')
    label.textContent = `#${tag}`
    const rm = document.createElement('button')
    rm.type = 'button'
    rm.textContent = '×'
    rm.setAttribute('aria-label', `移除标签 ${tag}`)
    rm.addEventListener('click', () => {
      tags = tags.filter((t) => t !== tag)
      currentRequestId = null
      failedRetryPayload = null
      renderTags()
    })
    chip.append(label, rm)
    tagChipsEl.appendChild(chip)
  }
}

function addTag(raw: string) {
  const clean = raw.replace(/^#+/, '').replace(/[,，\s]+/g, '').trim()
  if (!clean) return
  if (!tags.some((t) => t.toLowerCase() === clean.toLowerCase())) {
    tags = [...tags, clean]
    renderTags()
  }
}

function currentBodyMarkdown(): string {
  if (!extraction) return manualBodyInput.value.trim()
  if (extraction.restricted || !extraction.ok) {
    const manual = manualBodyInput.value.trim()
    if (manual) return manual
    if (extraction.url.startsWith('http://') || extraction.url.startsWith('https://')) {
      return `来源：[${clipTitleInput.value.trim() || extraction.url}](${extraction.url})`
    }
    return ''
  }
  if (activeScope === 'selection' && extraction.selectionMarkdown) {
    return extraction.selectionMarkdown
  }
  return extraction.fullMarkdown || extraction.selectionMarkdown || ''
}

function renderClipView() {
  renderConnectionStatus()
  if (!extraction) return

  const restrictedOrEmpty = Boolean(extraction.restricted || !extraction.ok)
  scopeRow.classList.toggle('hidden', restrictedOrEmpty)
  restrictedBox.classList.toggle('hidden', !restrictedOrEmpty)

  if (restrictedOrEmpty) {
    restrictedMsg.textContent =
      extraction.restrictedReason
      || '当前页面暂未提取到正文内容（可能是浏览器内置页或登录受限页）。你可以手动粘贴正文，或仅收藏当前网址。'
    selectionPreviewBox.classList.add('hidden')
  } else {
    scopeFullBtn.classList.toggle('active', activeScope === 'full')
    scopeSelectionBtn.classList.toggle('active', activeScope === 'selection')
    scopeSelectionBtn.disabled = !extraction.hasSelection
    scopeSelectionBtn.textContent = extraction.hasSelection
      ? extraction.selectionWordCount > 0
        ? `仅选中内容 · ${extraction.selectionWordCount} 字`
        : '仅选中内容 · 代码/片段'
      : '仅选中内容'

    const count = activeScope === 'selection' ? extraction.selectionWordCount : extraction.fullWordCount
    wordCountChip.textContent = count > 0 ? `${count} 字` : '代码/片段'

    if (activeScope === 'selection' && extraction.selectionPreview) {
      selectionPreviewText.textContent = extraction.selectionPreview
      selectionPreviewBox.classList.remove('hidden')
    } else {
      selectionPreviewBox.classList.add('hidden')
    }
  }

  // Banner for offline / no workspace
  if (!health.reachable && config.hasToken) {
    clipBanner.className = 'notice warn'
    clipBanner.textContent =
      '未检测到运行中的 Wikra。点击下方按钮将通过 wikra:// 自动唤醒 Wikra 并完成剪藏，或直接复制 / 下载 Markdown。'
    clipBanner.classList.remove('hidden')
  } else if (health.reachable && !health.workspaceOpen) {
    clipBanner.className = 'notice warn'
    clipBanner.textContent = 'Wikra 已运行但尚未打开本地知识库，剪藏时将自动尝试恢复上次打开的知识库。'
    clipBanner.classList.remove('hidden')
  } else {
    clipBanner.classList.add('hidden')
  }

  const isHttp = extraction.url.startsWith('http://') || extraction.url.startsWith('https://')
  if (!isHttp && !manualBodyInput.value.trim()) {
    clipSubmitBtn.disabled = true
    clipSubmitLabel.textContent = '当前页面无有效网址（可粘贴正文后下载）'
  } else {
    clipSubmitBtn.disabled = submitting
    if (submitting) {
      clipSubmitLabel.textContent = '正在发送到 Wikra…'
    } else if (!health.reachable) {
      clipSubmitLabel.textContent = clipSilentCheck.checked
        ? '后台唤醒并静默剪藏'
        : '唤醒并剪藏到 Wikra'
    } else if (clipSilentCheck.checked) {
      clipSubmitLabel.textContent = '静默剪藏到收件箱'
    } else if (restrictedOrEmpty && !manualBodyInput.value.trim()) {
      clipSubmitLabel.textContent = '仅收藏网址并打开 Wikra'
    } else {
      clipSubmitLabel.textContent = '剪藏并打开 Wikra'
    }
  }
}

function showResult(
  tone: 'success' | 'error',
  text: string,
  actions: { label: string; primary?: boolean; onClick: () => void }[] = [],
) {
  resultBox.className = `result-box ${tone}`
  resultText.textContent = text
  resultActions.innerHTML = ''
  for (const act of actions) {
    const btn = document.createElement('button')
    btn.type = 'button'
    btn.className = act.primary ? 'btn xs primary' : 'btn xs'
    btn.textContent = act.label
    btn.addEventListener('click', act.onClick)
    resultActions.appendChild(btn)
  }
  resultBox.classList.remove('hidden')
}

function hideResult() {
  resultBox.classList.add('hidden')
}

function renderWakeJob(job: ActiveClipJob) {
  activeJobRequestId = job.requestId
  if (job.stage === 'waking' || job.stage === 'waiting_ready' || job.stage === 'replaying') {
    showOnlyView('waking')
    wakeStep1.className = 'done'
    wakeStep2.className = job.stage === 'replaying' ? 'done' : 'active'
    wakeStep3.className = job.stage === 'replaying' ? 'active' : ''
    return
  }
  if (job.stage === 'succeeded' && job.receipt) {
    failedRetryPayload = null
    activeJobRequestId = null
    showOnlyView('clip')
    renderClipView()
    const r = job.receipt
    const dupNote = r.previousClipDate
      ? `（此前 ${r.previousClipDate} 曾剪藏过，已保留新快照）`
      : ''
    const msg = r.stubCompleted
      ? `已自动补全待抓取链接并存入：${r.rawPath}`
      : `已剪藏至 ${r.rawPath}${dupNote}`
    showResult('success', msg)
    void sendBg({ type: 'CLEAR_ACTIVE_JOB', requestId: job.requestId })
    return
  }
  if (job.stage === 'failed') {
    failedRetryPayload = job.payload
    currentRequestId = job.payload.requestId
    activeJobRequestId = null
    showOnlyView('clip')
    renderClipView()
    showClipError(
      job.errorCode || 'FAILED',
      job.errorMessage || '剪藏失败，请重试。',
      job.payload,
    )
    void sendBg({ type: 'CLEAR_ACTIVE_JOB', requestId: job.requestId })
  }
}

function showClipError(
  code: string,
  message: string,
  savedPayload?: ClipRequestPayload | null,
) {
  const actions: { label: string; primary?: boolean; onClick: () => void }[] = []
  if (code === 'UNAUTHORIZED') {
    actions.push({
      label: '重新配对',
      primary: true,
      onClick: () => {
        forcePairView = true
        pairPort.value = String(config.port)
        showPairIdle()
        showOnlyView('pair')
      },
    })
  } else if (code === 'VAULT_CHANGED') {
    actions.push({
      label: '刷新目标库',
      primary: true,
      onClick: async () => {
        health = await sendBg<HealthResult>({ type: 'CHECK_HEALTH' })
        currentRequestId = null
        failedRetryPayload = null
        renderClipView()
        if (health.reachable && health.vaultName) {
          showResult(
            'success',
            `目标知识库已刷新为「${health.vaultName} / ${health.clipsDir || 'raw/clips'}/」，请确认后再次点击剪藏。`,
          )
        } else {
          showResult('error', '当前未检测到已打开的知识库，请先在 Wikra 中确认目标知识库。')
        }
      },
    })
  } else if (code !== 'CANCELLED') {
    actions.push({
      label: '重试原请求（不重复写入）',
      primary: true,
      onClick: () => void submitClip(true, savedPayload ?? failedRetryPayload),
    })
  }
  showResult('error', message, actions)
}

function buildLocalMarkdown(): string {
  const title = clipTitleInput.value.trim() || extraction?.title || '未命名网页剪藏'
  const url = extraction?.url || ''
  return formatObsidianClipMarkdown({
    title,
    url,
    author: extraction?.author,
    published: extraction?.published,
    tags,
    note: clipNoteInput.value.trim() || null,
    markdown: currentBodyMarkdown(),
  })
}

async function submitClip(
  reuseRequestId = false,
  overridePayload?: ClipRequestPayload | null,
) {
  if (submitting) return
  let payload: ClipRequestPayload
  if (reuseRequestId && overridePayload) {
    payload = overridePayload
  } else {
    if (!extraction) return
    if (!extraction.url.startsWith('http://') && !extraction.url.startsWith('https://')) {
      showResult(
        'error',
        '仅支持剪藏 http:// 或 https:// 网页，当前页面可使用下方「复制 Markdown / 下载 .md」。',
      )
      return
    }

    const title = clipTitleInput.value.trim() || extraction.title || extraction.domain || '未命名网页'
    const markdown = currentBodyMarkdown()
    const restrictedOrEmpty = Boolean(extraction.restricted || !extraction.ok)
    const scope: ClipScope = restrictedOrEmpty
      ? (manualBodyInput.value.trim() ? 'full' : 'url_only')
      : activeScope

    if (!reuseRequestId || !currentRequestId) {
      currentRequestId = generateRequestId()
    }

    payload = {
      requestId: currentRequestId,
      url: extraction.url,
      title,
      markdown,
      author: extraction.author,
      published: extraction.published,
      tags: tags.length > 0 ? tags : ['clippings'],
      note: clipNoteInput.value.trim() || null,
      scope,
      openWikra: !clipSilentCheck.checked,
      expectedVault: health.reachable && health.vaultRoot ? health.vaultRoot : null,
    }
  }

  const bodyBytes = new TextEncoder().encode(JSON.stringify(payload)).length
  if (bodyBytes > MAX_CLIP_BYTES) {
    showResult(
      'error',
      '当前页面内容超过 2 MB 上限，建议改为「仅选中内容」剪藏，或使用下方「下载 .md」保存到本地。',
    )
    return
  }

  submitting = true
  activeJobRequestId = payload.requestId
  failedRetryPayload = payload
  hideResult()
  renderClipView()
  if (!health.reachable) {
    showOnlyView('waking')
  }

  try {
    const res = await sendBg<SendClipResponse>({ type: 'SEND_CLIP', payload })
    if (res.ok && res.receipt) {
      currentRequestId = null
      failedRetryPayload = null
      activeJobRequestId = null
      health = await sendBg<HealthResult>({ type: 'CHECK_HEALTH' })
      showOnlyView('clip')
      renderClipView()
      const r = res.receipt
      const dupNote = r.previousClipDate
        ? `（此前 ${r.previousClipDate} 曾剪藏过，已保留新快照）`
        : ''
      const suffix =
        r.focusDeferredReason === 'capture_active'
          ? '（检测到你正在快记，已静默入库）'
          : r.focusDeferredReason === 'silent'
            ? '（已静默存入收件箱）'
            : ''
      const msg = r.stubCompleted
        ? `已为待补全链接写入正文：${r.rawPath}`
        : `已剪藏至 ${r.rawPath}${dupNote}${suffix}`
      showResult('success', msg)
    } else {
      activeJobRequestId = null
      showOnlyView('clip')
      renderClipView()
      showClipError(
        res.errorCode || 'FAILED',
        res.errorMessage || '剪藏失败，请重试。',
        payload,
      )
    }
  } finally {
    submitting = false
    if (!viewClip.classList.contains('hidden')) {
      renderClipView()
    }
  }
}

function stopPairPolling() {
  if (pairPollTimer !== undefined) {
    clearInterval(pairPollTimer)
    pairPollTimer = undefined
  }
}

function showPairIdle(errMsg = '') {
  stopPairPolling()
  pairIdle.classList.remove('hidden')
  pairWaiting.classList.add('hidden')
  if (errMsg) {
    pairError.textContent = errMsg
    pairError.classList.remove('hidden')
  } else {
    pairError.classList.add('hidden')
  }
}

function beginPairWaiting(session: PendingPairSession) {
  const formatted =
    session.code.length === 6
      ? `${session.code.slice(0, 3)} · ${session.code.slice(3)}`
      : session.code
  pairCodeDisplay.textContent = formatted
  pairIdle.classList.add('hidden')
  pairWaiting.classList.remove('hidden')
  pairDeadline = session.expiresAt
  const initialLeft = Math.max(0, Math.ceil((pairDeadline - Date.now()) / 1000))
  pairCountdown.textContent = `等待确认中（${initialLeft}s）…`

  stopPairPolling()
  pairPollTimer = window.setInterval(async () => {
    const left = Math.max(0, Math.ceil((pairDeadline - Date.now()) / 1000))
    pairCountdown.textContent = `等待确认中（${left}s）…`
    if (left <= 0) {
      await sendBg({ type: 'CLEAR_PENDING_PAIR' })
      showPairIdle('配对验证码已过期，请重新点击连接。')
      return
    }
    const poll = await sendBg<PairPollResponse>({
      type: 'POLL_PAIRING',
      pairId: session.pairId,
      port: session.boundPort,
    })
    if (!poll.ok) return
    if (poll.status === 'approved') {
      stopPairPolling()
      forcePairView = false
      config = await sendBg<PublicExtensionConfig>({ type: 'GET_CONFIG' })
      health = await sendBg<HealthResult>({ type: 'CHECK_HEALTH' })
      showOnlyView('clip')
      renderClipView()
      showResult('success', '已成功配对本机 Wikra，现在可以一键剪藏网页了。')
    } else if (poll.status === 'rejected') {
      showPairIdle('已在 Wikra 窗口中拒绝本次连接请求。')
    } else if (poll.status === 'expired') {
      showPairIdle('配对已过期，请重新发起连接。')
    }
  }, 700)
}

async function handleStartPairing() {
  const portVal = Math.round(Number(pairPort.value) || config.port)
  if (portVal < 1024 || portVal > 65535) {
    showPairIdle('端口需在 1024 到 65535 之间。')
    return
  }
  config = await sendBg<PublicExtensionConfig>({ type: 'SAVE_CONFIG', patch: { port: portVal } })
  pairStartBtn.disabled = true
  pairError.classList.add('hidden')
  try {
    const res = await sendBg<PairStartResponse>({ type: 'START_PAIRING', portOverride: portVal })
    if (!res.ok || !res.pairId || !res.code || !res.boundPort) {
      showPairIdle(res.errorMessage || '无法连接到本机 Wikra，请先启动 Wikra 桌面端。')
      return
    }
    beginPairWaiting({
      pairId: res.pairId,
      code: res.code,
      boundPort: res.boundPort,
      expiresAt: Date.now() + (res.expiresInSec || 60) * 1000,
    })
  } finally {
    pairStartBtn.disabled = false
  }
}

async function handleSaveManualToken() {
  const token = manualTokenInput.value.trim()
  if (!token) {
    showPairIdle('请先粘贴从 Wikra 设置复制的配对密钥。')
    return
  }
  const portVal = Math.round(Number(pairPort.value) || config.port)
  manualTokenSaveBtn.disabled = true
  try {
    const probe = await sendBg<HealthResult>({
      type: 'CHECK_HEALTH',
      portOverride: portVal,
      tokenOverride: token,
    })
    if (probe.reachable && !probe.paired) {
      showPairIdle('该密钥与当前本机 Wikra 不匹配，请重新复制。')
      return
    }
    config = await sendBg<PublicExtensionConfig>({
      type: 'SAVE_CONFIG',
      patch: { port: portVal, token },
    })
    health = probe
    manualTokenInput.value = ''
    forcePairView = false
    await sendBg({ type: 'CLEAR_PENDING_PAIR' })
    showOnlyView('clip')
    renderClipView()
    showResult(
      'success',
      probe.reachable ? '手动密钥验证通过，已连接本机 Wikra。' : '已保存配对密钥（Wikra 启动后自动生效）。',
    )
  } finally {
    manualTokenSaveBtn.disabled = false
  }
}

async function extractCurrentTab(): Promise<ExtractionResult> {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true })
  const url = tab?.url || ''
  const title = tab?.title || ''
  let domain = ''
  try {
    domain = url ? new URL(url).hostname : ''
  } catch {
    domain = ''
  }

  if (!tab?.id || (!url.startsWith('http://') && !url.startsWith('https://'))) {
    return {
      ok: false,
      restricted: true,
      restrictedReason:
        '当前是浏览器系统页或扩展页，浏览器不允许脚本读取正文；如需保存内容，可手动粘贴后下载为 .md。',
      url,
      domain,
      title: title || '受限页面',
      author: null,
      published: null,
      fullMarkdown: '',
      selectionMarkdown: '',
      selectionPreview: '',
      fullWordCount: 0,
      selectionWordCount: 0,
      hasSelection: false,
    }
  }

  try {
    await chrome.scripting.executeScript({
      target: { tabId: tab.id },
      files: ['extractor.js'],
    })
    const results = await chrome.scripting.executeScript({
      target: { tabId: tab.id },
      func: () => {
        const fn = (globalThis as unknown as Record<string, unknown>).__wikraExtractPage
        return typeof fn === 'function' ? (fn as () => ExtractionResult)() : null
      },
    })
    const extracted = results?.[0]?.result as ExtractionResult | null
    if (extracted) return extracted
  } catch {
    // Restricted webstore/PDF/sandbox tab
  }

  return {
    ok: false,
    restricted: true,
    restrictedReason:
      '当前页面受浏览器安全策略限制（如应用商店或内嵌 PDF），无法自动提取正文；你可以直接「仅收藏网址」或手动粘贴摘录。',
    url,
    domain,
    title: title || domain || '网页收藏',
    author: null,
    published: null,
    fullMarkdown: '',
    selectionMarkdown: '',
    selectionPreview: '',
    fullWordCount: 0,
    selectionWordCount: 0,
    hasSelection: false,
  }
}

// Event bindings
themeBtn.addEventListener('click', async () => {
  const currentAttr = document.documentElement.getAttribute('data-theme')
  const next: ThemePreference = currentAttr === 'paper' ? 'slate' : 'paper'
  applyTheme(next)
  config = await sendBg<PublicExtensionConfig>({ type: 'SAVE_CONFIG', patch: { theme: next } })
})

settingsBtn.addEventListener('click', () => {
  settingsVisible = !settingsVisible
  if (settingsVisible) {
    cfgPort.value = String(config.port)
    cfgSilentDefault.checked = config.silentByDefault
    cfgFeedback.classList.add('hidden')
    renderConnectionStatus()
    showOnlyView('settings')
  } else {
    showAppropriateMainView()
  }
})

settingsCloseBtn.addEventListener('click', () => {
  settingsVisible = false
  showAppropriateMainView()
})

cfgSavePortBtn.addEventListener('click', async () => {
  const portVal = Math.round(Number(cfgPort.value) || config.port)
  if (portVal < 1024 || portVal > 65535) {
    cfgFeedback.className = 'notice error'
    cfgFeedback.textContent = '端口需在 1024 到 65535 之间。'
    cfgFeedback.classList.remove('hidden')
    return
  }
  config = await sendBg<PublicExtensionConfig>({ type: 'SAVE_CONFIG', patch: { port: portVal } })
  health = await sendBg<HealthResult>({ type: 'CHECK_HEALTH' })
  renderConnectionStatus()
  cfgFeedback.className = health.reachable ? 'notice success' : 'notice warn'
  cfgFeedback.textContent = health.reachable
    ? `已连接到 127.0.0.1:${health.boundPort}。`
    : `已保存端口 ${portVal}，当前未检测到运行中的 Wikra。`
  cfgFeedback.classList.remove('hidden')
})

cfgSilentDefault.addEventListener('change', async () => {
  config = await sendBg<PublicExtensionConfig>({
    type: 'SAVE_CONFIG',
    patch: { silentByDefault: cfgSilentDefault.checked },
  })
  clipSilentCheck.checked = config.silentByDefault
})

cfgRepairBtn.addEventListener('click', () => {
  settingsVisible = false
  forcePairView = true
  pairPort.value = String(config.port)
  showPairIdle()
  showOnlyView('pair')
})

cfgDisconnectBtn.addEventListener('click', async () => {
  config = await sendBg<PublicExtensionConfig>({ type: 'SAVE_CONFIG', patch: { token: '' } })
  await sendBg({ type: 'CLEAR_PENDING_PAIR' })
  health = await sendBg<HealthResult>({ type: 'CHECK_HEALTH' })
  renderConnectionStatus()
  cfgFeedback.className = 'notice'
  cfgFeedback.textContent = '已清除本地配对密钥，下次剪藏前需重新配对。'
  cfgFeedback.classList.remove('hidden')
})

pairStartBtn.addEventListener('click', () => void handleStartPairing())
pairCancelBtn.addEventListener('click', async () => {
  await sendBg({ type: 'CLEAR_PENDING_PAIR' })
  showPairIdle()
})
manualTokenSaveBtn.addEventListener('click', () => void handleSaveManualToken())

wakeCancelBtn.addEventListener('click', async () => {
  await sendBg({ type: 'CLEAR_ACTIVE_JOB', requestId: activeJobRequestId ?? undefined })
  activeJobRequestId = null
  submitting = false
  showOnlyView('clip')
  renderClipView()
})

scopeFullBtn.addEventListener('click', () => {
  activeScope = 'full'
  currentRequestId = null
  failedRetryPayload = null
  renderClipView()
})

scopeSelectionBtn.addEventListener('click', () => {
  if (!extraction?.hasSelection) return
  activeScope = 'selection'
  currentRequestId = null
  failedRetryPayload = null
  renderClipView()
})

manualBodyInput.addEventListener('input', () => {
  currentRequestId = null
  failedRetryPayload = null
  renderClipView()
})

clipTitleInput.addEventListener('input', () => {
  currentRequestId = null
  failedRetryPayload = null
})

clipNoteInput.addEventListener('input', () => {
  currentRequestId = null
  failedRetryPayload = null
})

tagInput.addEventListener('keydown', (e) => {
  if (e.key === 'Enter' || e.key === ',') {
    e.preventDefault()
    addTag(tagInput.value)
    tagInput.value = ''
    currentRequestId = null
    failedRetryPayload = null
  } else if (e.key === 'Backspace' && !tagInput.value && tags.length > 0) {
    tags = tags.slice(0, -1)
    renderTags()
    currentRequestId = null
    failedRetryPayload = null
  }
})

tagInput.addEventListener('blur', () => {
  if (tagInput.value.trim()) {
    addTag(tagInput.value)
    tagInput.value = ''
  }
})

noteToggleBtn.addEventListener('click', () => {
  const hidden = clipNoteInput.classList.toggle('hidden')
  noteToggleBtn.textContent = hidden ? '+ 添加一句批注（可选）' : '− 收起批注'
  if (!hidden) clipNoteInput.focus()
})

clipSilentCheck.addEventListener('change', () => {
  renderClipView()
})

clipSubmitBtn.addEventListener('click', () => void submitClip(false))

copyMdBtn.addEventListener('click', async () => {
  try {
    await navigator.clipboard.writeText(buildLocalMarkdown())
    copyMdBtn.textContent = '已复制 ✓'
    setTimeout(() => {
      copyMdBtn.textContent = '复制 Markdown'
    }, 1800)
  } catch {
    showResult('error', '无法访问剪贴板，请改用「下载 .md」。')
  }
})

downloadMdBtn.addEventListener('click', () => {
  const md = buildLocalMarkdown()
  const filename = buildSafeMarkdownFilename(
    clipTitleInput.value.trim() || extraction?.title || 'wikra-clip',
  )
  const blob = new Blob([md], { type: 'text/markdown;charset=utf-8' })
  const blobUrl = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = blobUrl
  a.download = filename
  a.click()
  setTimeout(() => URL.revokeObjectURL(blobUrl), 1500)
  downloadMdBtn.textContent = '已下载 ✓'
  setTimeout(() => {
    downloadMdBtn.textContent = '下载 .md'
  }, 1800)
})

document.addEventListener('keydown', (e) => {
  if (e.isComposing) return
  if ((e.ctrlKey || e.metaKey) && e.key === 'Enter' && !viewClip.classList.contains('hidden')) {
    e.preventDefault()
    void submitClip(false)
  }
})

chrome.runtime.onMessage.addListener((msg: { type?: string; job?: ActiveClipJob }) => {
  if (msg?.type === 'JOB_UPDATE' && msg.job) {
    renderWakeJob(msg.job)
  }
})

function showAppropriateMainView() {
  if (forcePairView || !config.hasToken || (health.reachable && !health.paired)) {
    pairPort.value = String(config.port)
    showPairIdle()
    showOnlyView('pair')
    return
  }
  showOnlyView('clip')
  renderClipView()
}

async function bootstrap() {
  showOnlyView('loading')
  const [loadedCfg, activeJob, pendingPair] = await Promise.all([
    sendBg<PublicExtensionConfig>({ type: 'GET_CONFIG' }),
    sendBg<ActiveClipJob | null>({ type: 'GET_ACTIVE_JOB' }),
    sendBg<PendingPairSession | null>({ type: 'GET_PENDING_PAIR' }),
  ])
  config = loadedCfg
  applyTheme(config.theme)
  tags = [...config.defaultTags]
  renderTags()
  clipSilentCheck.checked = config.silentByDefault

  const [probe, extracted] = await Promise.all([
    sendBg<HealthResult>({ type: 'CHECK_HEALTH' }),
    extractCurrentTab(),
  ])
  health = probe
  extraction = extracted
  clipTitleInput.value = extracted.title
  activeScope = extracted.hasSelection ? 'selection' : 'full'

  renderConnectionStatus()

  // Resume active pairing session if popup was closed while confirming 6-digit code in Wikra.
  if (pendingPair && pendingPair.expiresAt > Date.now() && (!config.hasToken || !health.paired)) {
    pairPort.value = String(config.port)
    showOnlyView('pair')
    beginPairWaiting(pendingPair)
    return
  }

  if (activeJob && Date.now() - activeJob.startedAt < 60000) {
    renderWakeJob(activeJob)
    return
  }
  showAppropriateMainView()
}

void bootstrap()
