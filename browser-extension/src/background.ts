import { generateRequestId } from './markdown'
import {
  DEFAULT_CONFIG,
  type ActiveClipJob,
  type BackgroundMessage,
  type ClipReceipt,
  type ClipRequestPayload,
  type ExtensionConfig,
  type ExtractionResult,
  type HealthResult,
  type PairPollResponse,
  type PairStartResponse,
  type PendingPairSession,
  type PublicExtensionConfig,
  type SendClipResponse,
} from './types'

const CONFIG_KEY = 'wikra_clipper_config_v1'
const JOB_KEY = 'wikra_clipper_active_job'
const PAIR_KEY = 'wikra_clipper_pending_pair'
const MENU_CLIP_PAGE = 'wikra-clip-page'
const MENU_CLIP_SELECTION = 'wikra-clip-selection'

let lastBoundPort: number | null = null
let activeCancelId: string | null = null

async function initStorageAccessLevel() {
  try {
    if (chrome.storage.local.setAccessLevel) {
      await chrome.storage.local.setAccessLevel({ accessLevel: 'TRUSTED_CONTEXTS' })
    }
  } catch {
    // Older Chromium builds without setAccessLevel
  }
}

function registerContextMenus() {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({
      id: MENU_CLIP_PAGE,
      title: '剪藏当前网页到 Wikra',
      contexts: ['page'],
    })
    chrome.contextMenus.create({
      id: MENU_CLIP_SELECTION,
      title: '剪藏选中内容到 Wikra',
      contexts: ['selection'],
    })
  })
}

chrome.runtime.onInstalled.addListener(() => {
  void initStorageAccessLevel()
  registerContextMenus()
})

chrome.runtime.onStartup.addListener(() => {
  void initStorageAccessLevel()
})

async function getConfig(): Promise<ExtensionConfig> {
  const stored = await chrome.storage.local.get(CONFIG_KEY)
  const raw = (stored[CONFIG_KEY] || {}) as Partial<ExtensionConfig>
  const port =
    typeof raw.port === 'number' && raw.port >= 1024 && raw.port <= 65535
      ? Math.round(raw.port)
      : DEFAULT_CONFIG.port
  const defaultTags = Array.isArray(raw.defaultTags)
    ? raw.defaultTags.map((t) => String(t).trim()).filter(Boolean)
    : DEFAULT_CONFIG.defaultTags
  return {
    port,
    token: typeof raw.token === 'string' ? raw.token.trim() : '',
    theme: raw.theme === 'slate' || raw.theme === 'paper' ? raw.theme : 'auto',
    defaultTags: defaultTags.length > 0 ? defaultTags : ['clippings'],
    silentByDefault: Boolean(raw.silentByDefault),
  }
}

function toPublicConfig(cfg: ExtensionConfig): PublicExtensionConfig {
  return {
    port: cfg.port,
    hasToken: cfg.token.length > 0,
    theme: cfg.theme,
    defaultTags: cfg.defaultTags,
    silentByDefault: cfg.silentByDefault,
  }
}

async function saveConfig(patch: Partial<ExtensionConfig>): Promise<ExtensionConfig> {
  const current = await getConfig()
  const next: ExtensionConfig = {
    ...current,
    ...patch,
    port:
      typeof patch.port === 'number' && patch.port >= 1024 && patch.port <= 65535
        ? Math.round(patch.port)
        : current.port,
    token: typeof patch.token === 'string' ? patch.token.trim() : current.token,
  }
  await chrome.storage.local.set({ [CONFIG_KEY]: next })
  if (patch.port !== undefined && patch.port !== current.port) {
    lastBoundPort = null
  }
  return next
}

function candidatePorts(basePort: number): number[] {
  const ports: number[] = []
  if (lastBoundPort && lastBoundPort >= basePort && lastBoundPort <= basePort + 4) {
    ports.push(lastBoundPort)
  }
  for (let offset = 0; offset < 5; offset += 1) {
    const p = basePort + offset
    if (p <= 65535 && !ports.includes(p)) {
      ports.push(p)
    }
  }
  return ports
}

async function fetchLoopback(
  url: string,
  init: RequestInit,
  timeoutMs: number,
): Promise<Response> {
  const controller = new AbortController()
  const timer = setTimeout(() => controller.abort(), timeoutMs)
  try {
    return await fetch(url, {
      ...init,
      redirect: 'error',
      signal: controller.signal,
    })
  } finally {
    clearTimeout(timer)
  }
}

function parseErrorCode(data: Record<string, unknown>, status: number): string {
  const code = data.code ?? data.error
  return typeof code === 'string' && code.trim() ? code.trim() : `HTTP_${status}`
}

/**
 * Two-step loopback discovery:
 * 1) Probe candidate ports ANONYMOUSLY (no X-Wikra-Token) and verify X-Wikra-App + JSON identity.
 * 2) Only send X-Wikra-Token to the verified Wikra port, never trusting any port number from JSON.
 */
async function checkHealth(
  portOverride?: number,
  tokenOverride?: string,
): Promise<HealthResult> {
  const cfg = await getConfig()
  const basePort = portOverride ?? cfg.port
  const token = tokenOverride !== undefined ? tokenOverride.trim() : cfg.token

  let verifiedPort: number | null = null
  let anonWorkspaceOpen = false

  for (const port of candidatePorts(basePort)) {
    try {
      const res = await fetchLoopback(
        `http://127.0.0.1:${port}/v1/health`,
        { method: 'GET' },
        1100,
      )
      if (!res.ok || res.redirected) continue
      if (res.headers.get('X-Wikra-App') !== 'wikra') continue
      const data = (await res.json()) as Record<string, unknown>
      if (data && data.ok === true && data.app === 'wikra' && data.version === '1') {
        verifiedPort = port
        anonWorkspaceOpen = Boolean(data.workspaceOpen)
        break
      }
    } catch {
      // Try next candidate port
    }
  }

  if (verifiedPort === null) {
    lastBoundPort = null
    return {
      reachable: false,
      paired: false,
      workspaceOpen: false,
      boundPort: null,
      vaultName: null,
      vaultRoot: null,
      clipsDir: null,
    }
  }

  lastBoundPort = verifiedPort
  if (!token) {
    return {
      reachable: true,
      paired: false,
      workspaceOpen: anonWorkspaceOpen,
      boundPort: verifiedPort,
      vaultName: null,
      vaultRoot: null,
      clipsDir: null,
    }
  }

  // Step 2: Authenticated check strictly against the already-verified Wikra port
  try {
    const res = await fetchLoopback(
      `http://127.0.0.1:${verifiedPort}/v1/health`,
      {
        method: 'GET',
        headers: { 'X-Wikra-Token': token },
      },
      1500,
    )
    if (res.ok && !res.redirected && res.headers.get('X-Wikra-App') === 'wikra') {
      const data = (await res.json()) as Record<string, unknown>
      if (data && data.ok === true && data.app === 'wikra' && data.version === '1') {
        return {
          reachable: true,
          paired: Boolean(data.paired),
          workspaceOpen: Boolean(data.workspaceOpen),
          boundPort: verifiedPort,
          vaultName: typeof data.vaultName === 'string' ? data.vaultName : null,
          vaultRoot: typeof data.vaultRoot === 'string' ? data.vaultRoot : null,
          clipsDir: typeof data.clipsDir === 'string' ? data.clipsDir : null,
        }
      }
    }
  } catch {
    // Fall back to reachable-but-unverified-auth state
  }

  return {
    reachable: true,
    paired: false,
    workspaceOpen: anonWorkspaceOpen,
    boundPort: verifiedPort,
    vaultName: null,
    vaultRoot: null,
    clipsDir: null,
  }
}

async function getPendingPair(): Promise<PendingPairSession | null> {
  const stored = await chrome.storage.session.get(PAIR_KEY)
  const session = stored[PAIR_KEY] as PendingPairSession | undefined
  if (!session) return null
  if (session.expiresAt <= Date.now()) {
    await chrome.storage.session.remove(PAIR_KEY)
    return null
  }
  return session
}

async function setPendingPair(session: PendingPairSession | null): Promise<void> {
  if (session) {
    await chrome.storage.session.set({ [PAIR_KEY]: session })
  } else {
    await chrome.storage.session.remove(PAIR_KEY)
  }
}

async function startPairing(portOverride?: number): Promise<PairStartResponse> {
  const health = await checkHealth(portOverride)
  if (!health.reachable || !health.boundPort) {
    return {
      ok: false,
      errorCode: 'UNREACHABLE',
      errorMessage: '未检测到运行中的 Wikra，请先启动 Wikra 桌面端后再点击连接。',
    }
  }
  const clientName = navigator.userAgent.includes('Edg/')
    ? 'Edge · Wikra 网页剪藏扩展'
    : 'Chrome · Wikra 网页剪藏扩展'
  try {
    const res = await fetchLoopback(
      `http://127.0.0.1:${health.boundPort}/v1/pair/start`,
      {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ clientName }),
      },
      5000,
    )
    const data = (await res.json().catch(() => ({}))) as Record<string, unknown>
    if (!res.ok || data.ok !== true) {
      return {
        ok: false,
        errorCode: parseErrorCode(data, res.status),
        errorMessage: String(data.message || '发起配对失败，请重试。'),
      }
    }
    const pairId = String(data.pairId || '')
    const code = String(data.code || '')
    const expiresInSec = Number(data.expiresInSec || 60)
    await setPendingPair({
      pairId,
      code,
      boundPort: health.boundPort,
      expiresAt: Date.now() + expiresInSec * 1000,
    })
    return {
      ok: true,
      pairId,
      code,
      expiresInSec,
      boundPort: health.boundPort,
    }
  } catch {
    return {
      ok: false,
      errorCode: 'NETWORK_ERROR',
      errorMessage: '无法连接到本机 Wikra 配对接口，请确认端口未被占用。',
    }
  }
}

async function pollPairing(pairId: string, port: number): Promise<PairPollResponse> {
  try {
    const res = await fetchLoopback(
      `http://127.0.0.1:${port}/v1/pair/poll?pairId=${encodeURIComponent(pairId)}`,
      { method: 'GET' },
      3000,
    )
    const data = (await res.json().catch(() => ({}))) as Record<string, unknown>
    if (!res.ok || data.ok !== true) {
      return {
        ok: false,
        errorCode: parseErrorCode(data, res.status),
        errorMessage: String(data.message || '查询配对状态失败'),
      }
    }
    const status = String(data.status || 'expired') as PairPollResponse['status']
    if (status === 'approved' && typeof data.token === 'string' && data.token.trim()) {
      await saveConfig({ token: data.token.trim() })
      await setPendingPair(null)
    } else if (status === 'rejected' || status === 'expired') {
      await setPendingPair(null)
    }
    return { ok: true, status }
  } catch {
    return {
      ok: false,
      errorCode: 'NETWORK_ERROR',
      errorMessage: '轮询配对状态时连接中断',
    }
  }
}

async function setActiveJob(job: ActiveClipJob | null): Promise<void> {
  if (job) {
    await chrome.storage.session.set({ [JOB_KEY]: job })
    try {
      await chrome.runtime.sendMessage({ type: 'JOB_UPDATE', job })
    } catch {
      // Popup is closed; job persists in chrome.storage.session
    }
  } else {
    await chrome.storage.session.remove(JOB_KEY)
  }
}

async function getActiveJob(): Promise<ActiveClipJob | null> {
  const data = await chrome.storage.session.get(JOB_KEY)
  return (data[JOB_KEY] as ActiveClipJob | undefined) ?? null
}

interface WakeHelperTab {
  helperTabId?: number
  prevTabId?: number
}

async function openWakeHelperTab(silent: boolean): Promise<WakeHelperTab> {
  const [prevTab] = await chrome.tabs.query({ active: true, currentWindow: true })
  const wakeUrl = silent ? 'wikra://clip?silent=1' : 'wikra://clip'
  // Keep tab active when opening protocol so Chrome/Edge can display the first-time confirmation dialog.
  const helper = await chrome.tabs.create({ url: wakeUrl, active: true })
  return { helperTabId: helper.id, prevTabId: prevTab?.id }
}

async function cleanupWakeHelperTab(helper: WakeHelperTab) {
  if (helper.helperTabId !== undefined) {
    try {
      const current = await chrome.tabs.get(helper.helperTabId)
      const u = current.url || current.pendingUrl || ''
      if (!u || u === 'about:blank' || u.startsWith('wikra://')) {
        await chrome.tabs.remove(helper.helperTabId)
      }
    } catch {
      // Already closed
    }
  }
  if (helper.prevTabId !== undefined) {
    try {
      await chrome.tabs.update(helper.prevTabId, { active: true })
    } catch {
      // Original tab closed
    }
  }
}

async function postClipToPort(
  port: number,
  token: string,
  payload: ClipRequestPayload,
): Promise<SendClipResponse> {
  try {
    const res = await fetchLoopback(
      `http://127.0.0.1:${port}/v1/clip`,
      {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          'X-Wikra-Token': token,
        },
        body: JSON.stringify(payload),
      },
      10000,
    )
    const data = (await res.json().catch(() => ({}))) as Record<string, unknown>
    if (!res.ok) {
      const errorCode = parseErrorCode(data, res.status)
      const errorMessage = String(data.message || `剪藏请求失败（HTTP ${res.status}）`)
      return { ok: false, errorCode, errorMessage }
    }
    const receipt: ClipReceipt = {
      itemId: String(data.itemId || ''),
      rawPath: String(data.rawPath || ''),
      duplicated: Boolean(data.duplicated),
      stubCompleted: Boolean(data.stubCompleted),
      previousClipDate:
        typeof data.previousClipDate === 'string' ? data.previousClipDate : null,
      opened: Boolean(data.opened),
      focusDeferredReason:
        typeof data.focusDeferredReason === 'string' ? data.focusDeferredReason : null,
    }
    return { ok: true, receipt }
  } catch (err) {
    const isAbort = err instanceof DOMException && err.name === 'AbortError'
    return {
      ok: false,
      errorCode: isAbort ? 'TIMEOUT' : 'NETWORK_ERROR',
      errorMessage: isAbort
        ? '写入 Wikra 超时，可点击重试（同一请求不会重复生成文件）。'
        : '无法连接到本机 Wikra，请检查软件是否正常运行。',
    }
  }
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms))
}

function isCancelled(requestId: string): boolean {
  return activeCancelId === requestId
}

async function performClip(payload: ClipRequestPayload): Promise<SendClipResponse> {
  const cfg = await getConfig()
  if (!cfg.token) {
    return {
      ok: false,
      errorCode: 'UNAUTHORIZED',
      errorMessage: '扩展尚未与 Wikra 配对，请先点击「一键连接 Wikra」。',
    }
  }

  activeCancelId = null
  const jobBase = {
    requestId: payload.requestId,
    title: payload.title || '网页剪藏',
    payload,
    startedAt: Date.now(),
  }

  // Register active job BEFORE initial health probe so immediate cancellation always works.
  await setActiveJob({ ...jobBase, stage: 'sending' })

  const health = await checkHealth()
  if (isCancelled(payload.requestId)) {
    await setActiveJob(null)
    return { ok: false, errorCode: 'CANCELLED', errorMessage: '已取消本次剪藏。' }
  }

  if (health.reachable && health.boundPort) {
    if (!health.paired) {
      const fail: SendClipResponse = {
        ok: false,
        errorCode: 'UNAUTHORIZED',
        errorMessage: '配对密钥无效或已在 Wikra 设置中重置，请重新配对。',
      }
      await setActiveJob({
        ...jobBase,
        stage: 'failed',
        errorCode: fail.errorCode,
        errorMessage: fail.errorMessage,
      })
      return fail
    }
    const sent = await postClipToPort(health.boundPort, cfg.token, payload)
    if (sent.ok && sent.receipt) {
      await setActiveJob({ ...jobBase, stage: 'succeeded', receipt: sent.receipt })
    } else {
      await setActiveJob({
        ...jobBase,
        stage: 'failed',
        errorCode: sent.errorCode,
        errorMessage: sent.errorMessage,
      })
    }
    return sent
  }

  // Cold-start wakeup via wikra:// protocol + health polling + idempotent replay
  await setActiveJob({ ...jobBase, stage: 'waking' })
  let helper: WakeHelperTab = {}
  try {
    helper = await openWakeHelperTab(!payload.openWikra)
  } catch {
    const fail: SendClipResponse = {
      ok: false,
      errorCode: 'WAKE_FAILED',
      errorMessage: '无法触发 wikra:// 唤醒协议，请手动打开 Wikra 后重试，或先复制 / 下载 Markdown。',
    }
    await setActiveJob({
      ...jobBase,
      stage: 'failed',
      errorCode: fail.errorCode,
      errorMessage: fail.errorMessage,
    })
    return fail
  }

  await setActiveJob({ ...jobBase, stage: 'waiting_ready' })
  // Allow up to 15 seconds so first-time users have enough time to confirm Chrome's protocol dialog.
  const deadline = Date.now() + 15000
  let readyHealth: HealthResult | null = null

  while (Date.now() < deadline) {
    if (isCancelled(payload.requestId)) {
      await cleanupWakeHelperTab(helper)
      await setActiveJob(null)
      return {
        ok: false,
        errorCode: 'CANCELLED',
        errorMessage: '已取消唤醒等待。',
      }
    }
    await sleep(350)
    const probe = await checkHealth()
    if (probe.reachable && probe.boundPort) {
      readyHealth = probe
      break
    }
  }

  await cleanupWakeHelperTab(helper)

  if (isCancelled(payload.requestId)) {
    await setActiveJob(null)
    return { ok: false, errorCode: 'CANCELLED', errorMessage: '已取消唤醒等待。' }
  }

  if (!readyHealth || !readyHealth.boundPort) {
    const fail: SendClipResponse = {
      ok: false,
      errorCode: 'WAKE_TIMEOUT',
      errorMessage:
        '等待 Wikra 启动超时。请确认已在「Wikra 设置 → 浏览器网页剪藏」一键绑定 wikra:// 协议，或手动打开 Wikra 后点击重试。',
    }
    await setActiveJob({
      ...jobBase,
      stage: 'failed',
      errorCode: fail.errorCode,
      errorMessage: fail.errorMessage,
    })
    return fail
  }

  if (!readyHealth.paired) {
    const fail: SendClipResponse = {
      ok: false,
      errorCode: 'UNAUTHORIZED',
      errorMessage: 'Wikra 已启动，但配对密钥已失效，请重新配对。',
    }
    await setActiveJob({
      ...jobBase,
      stage: 'failed',
      errorCode: fail.errorCode,
      errorMessage: fail.errorMessage,
    })
    return fail
  }

  await setActiveJob({ ...jobBase, stage: 'replaying' })
  if (isCancelled(payload.requestId)) {
    await setActiveJob(null)
    return { ok: false, errorCode: 'CANCELLED', errorMessage: '已取消本次剪藏。' }
  }

  // Preserve original expectedVault verbatim so cold-start never writes silently into a different vault.
  const replayed = await postClipToPort(readyHealth.boundPort, cfg.token, payload)
  if (replayed.ok && replayed.receipt) {
    await setActiveJob({ ...jobBase, stage: 'succeeded', receipt: replayed.receipt })
    return { ...replayed, wokeWikra: true }
  }

  await setActiveJob({
    ...jobBase,
    stage: 'failed',
    errorCode: replayed.errorCode,
    errorMessage: replayed.errorMessage,
  })
  return { ...replayed, wokeWikra: true }
}

async function flashBadge(text: string, color: string, durationMs: number) {
  try {
    await chrome.action.setBadgeBackgroundColor({ color })
    await chrome.action.setBadgeText({ text })
    setTimeout(() => {
      void chrome.action.setBadgeText({ text: '' })
    }, durationMs)
  } catch {
    // Ignore badge errors
  }
}

async function extractTab(tabId: number): Promise<ExtractionResult | null> {
  try {
    await chrome.scripting.executeScript({
      target: { tabId },
      files: ['extractor.js'],
    })
    const results = await chrome.scripting.executeScript({
      target: { tabId },
      func: () => {
        const fn = (globalThis as unknown as Record<string, unknown>).__wikraExtractPage
        return typeof fn === 'function' ? (fn as () => ExtractionResult)() : null
      },
    })
    return (results?.[0]?.result as ExtractionResult | null) ?? null
  } catch {
    return null
  }
}

chrome.contextMenus.onClicked.addListener((info, tab) => {
  if (!tab?.id || !tab.url || (!tab.url.startsWith('http://') && !tab.url.startsWith('https://'))) {
    void flashBadge('!', '#dc2626', 3500)
    return
  }
  const tabId = tab.id
  const tabUrl = tab.url
  const tabTitle = tab.title || tabUrl
  const selectionOnly = info.menuItemId === MENU_CLIP_SELECTION

  void (async () => {
    await chrome.action.setBadgeBackgroundColor({ color: '#2b8a78' })
    await chrome.action.setBadgeText({ text: '…' })
    const cfg = await getConfig()
    const extracted = await extractTab(tabId)
    const markdown = selectionOnly
      ? extracted?.selectionMarkdown || info.selectionText || ''
      : extracted?.fullMarkdown || extracted?.selectionMarkdown || ''
    const payload: ClipRequestPayload = {
      requestId: generateRequestId(),
      url: extracted?.url || tabUrl,
      title: extracted?.title || tabTitle,
      markdown: markdown || `[${tabTitle}](${tabUrl})`,
      author: extracted?.author ?? null,
      published: extracted?.published ?? null,
      tags: cfg.defaultTags,
      note: null,
      scope: selectionOnly ? 'selection' : markdown ? 'full' : 'url_only',
      openWikra: !cfg.silentByDefault,
      expectedVault: null,
    }
    const res = await performClip(payload)
    if (res.ok) {
      await flashBadge('✓', '#2b8a78', 3500)
    } else {
      await flashBadge('!', '#dc2626', 4500)
    }
  })()
})

chrome.runtime.onMessage.addListener((msg: BackgroundMessage, _sender, sendResponse) => {
  void (async () => {
    switch (msg.type) {
      case 'GET_CONFIG':
        sendResponse(toPublicConfig(await getConfig()))
        break
      case 'SAVE_CONFIG':
        sendResponse(toPublicConfig(await saveConfig(msg.patch)))
        break
      case 'CHECK_HEALTH':
        sendResponse(await checkHealth(msg.portOverride, msg.tokenOverride))
        break
      case 'START_PAIRING':
        sendResponse(await startPairing(msg.portOverride))
        break
      case 'POLL_PAIRING':
        sendResponse(await pollPairing(msg.pairId, msg.port))
        break
      case 'GET_PENDING_PAIR':
        sendResponse(await getPendingPair())
        break
      case 'CLEAR_PENDING_PAIR':
        await setPendingPair(null)
        sendResponse({ ok: true })
        break
      case 'SEND_CLIP':
        sendResponse(await performClip(msg.payload))
        break
      case 'GET_ACTIVE_JOB':
        sendResponse(await getActiveJob())
        break
      case 'CLEAR_ACTIVE_JOB': {
        if (msg.requestId) {
          activeCancelId = msg.requestId
        } else {
          const job = await getActiveJob()
          if (job) activeCancelId = job.requestId
        }
        await setActiveJob(null)
        sendResponse({ ok: true })
        break
      }
      default:
        sendResponse({ ok: false })
    }
  })()
  return true
})
