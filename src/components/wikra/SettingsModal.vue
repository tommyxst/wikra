<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { api, type AppSettings } from '../../api/client'
import { parseAppError, type UiError } from '../../api/errors'
import ErrorNotice from '../ErrorNotice.vue'
import type {
  AgentIntegration,
  ClipperStatus,
  CredentialReference,
  CredentialSlot,
  CredentialState,
  DocWidthMode,
  HotkeyStatus,
  IndexRebuildResult,
  IntegrationsConfig,
  McpTestResult,
  ThemeName,
  VaultConfigState,
  VaultConfigStatus,
} from '../../m2'
import {
  DEFAULT_CONFIG_EXCLUDES,
  isLoopbackUrl,
  normalizeVaultRelPath,
  resolveVaultZone,
} from '../../utils/wikra'

const credentialLabels: Record<CredentialState, string> = {
  unlinked: '未保存密钥',
  linked: '已安全保存',
  missing: '系统安全存储中未找到密钥',
  unavailable: '暂无法读取系统安全存储',
  invalid: '与当前知识库不匹配',
}

const props = defineProps<{
  open: boolean
  desktop: boolean
  session: string
  vaultRoot: string
  rawDir: string
  captureDir: string
  vaultConfigState?: VaultConfigState | null
  vaultMappingOpen?: boolean
  settings: AppSettings
  hotkey?: HotkeyStatus
  hotkeyBusy: boolean
  hotkeyError: UiError | null
}>()

const emit = defineEmits<{
  close: []
  settingsSaved: [settings: AppSettings]
  integrationsUpdated: [config: IntegrationsConfig]
  hotkeyRequest: [choice?: string]
  openOnboarding: []
  openVaultMapping: []
  indexRebuilt: [result: IndexRebuildResult]
}>()

// Section 1 & 4: AppSettings local draft
const theme = ref<ThemeName>('slate')
const docWidth = ref<DocWidthMode>('readable')
const allowNoteFulltextToModel = ref(true)
const quietOrganize = ref(true)
const autoOrganize = ref(true)
const autoSyncMemory = ref(false)
const bufferSeconds = ref(60)
const savingGeneral = ref(false)
const generalError = ref<UiError | null>(null)
const generalFeedback = ref('')

// Section 2 & 3: Model & OpenViking integrations
const modelEndpoint = ref('')
const modelName = ref('')
const modelEnabled = ref(false)
const modelSecret = ref('')
const modelCred = ref<CredentialReference | undefined>(undefined)
const modelOptions = ref<string[]>([])
const loadingModels = ref(false)
const modelBusy = ref(false)
const modelFeedback = ref('')
const modelError = ref<UiError | null>(null)

const ovEnabled = ref(false)
const ovEndpoint = ref('http://127.0.0.1:1933')
const ovNamespace = ref('default')
const ovSyncResources = ref(true)
const ovCommitMemories = ref(true)
const ovSecret = ref('')
const ovCred = ref<CredentialReference | undefined>(undefined)
const ovBusy = ref(false)
const ovFeedback = ref('')
const ovError = ref<UiError | null>(null)

const loadingIntegrations = ref(false)
const integrationsError = ref<UiError | null>(null)

// Section 5: Hotkey, Vault Directory Roles Overview & Index
const hotkeyChoice = ref('')
const rebuilding = ref(false)
const rebuildMessage = ref('')
const rebuildError = ref<UiError | null>(null)

// Section 6: External Agent Integration (Read-Only MCP & SKILL.md)
type SnippetTab = 'claudeCli' | 'mcpJson' | 'codexToml'
const agentInfo = ref<AgentIntegration | null>(null)
const loadingAgent = ref(false)
const agentError = ref<UiError | null>(null)
const snippetTab = ref<SnippetTab>('claudeCli')
const copiedKey = ref('')
let copyResetTimer: number | undefined
const testingMcp = ref(false)
const mcpTestResult = ref<McpTestResult | null>(null)
const mcpTestError = ref<UiError | null>(null)
const exportingSkill = ref(false)
const skillFeedback = ref('')
const skillError = ref<UiError | null>(null)
const selectedRawAllow = ref<string[]>([])
const savingRawAllow = ref(false)
const rawAllowFeedback = ref('')
const rawAllowError = ref<UiError | null>(null)

// Section 7: Web Clipper (Chrome / Edge Extension)
const clipperStatus = ref<ClipperStatus | null>(null)
const loadingClipper = ref(false)
const clipperEnabledDraft = ref(true)
const clipperPortDraft = ref(39812)
const clipperBusy = ref(false)
const clipperProtocolBusy = ref(false)
const clipperTokenBusy = ref(false)
const confirmResetToken = ref(false)
const clipperFeedback = ref('')
const clipperError = ref<UiError | null>(null)

const snippetTitle = computed(() => {
  if (snippetTab.value === 'claudeCli') return '终端注册命令（Claude Code）'
  if (snippetTab.value === 'mcpJson') return 'JSON 配置片段（适用于 Claude Desktop 与 Antigravity mcp_config.json）'
  return 'TOML 配置块（适用于 Codex 配置文件）'
})

const activeSnippetText = computed(() => {
  const s = agentInfo.value?.snippets
  if (!s) return ''
  if (snippetTab.value === 'claudeCli') return s.claudeCli
  if (snippetTab.value === 'mcpJson') return s.mcpJson
  return s.codexToml
})

const rawAllowPolicySummary = computed(() => {
  const n = selectedRawAllow.value.length
  return n === 0
    ? '当前范围：仅已设置的知识页文件夹（未开放原文）'
    : `当前范围：知识页文件夹 + 已开放 ${n} 个原文文件夹`
})

const effectiveConfigStatus = computed<VaultConfigStatus>(
  () => agentInfo.value?.configStatus ?? props.vaultConfigState?.configStatus ?? 'standard_default',
)

const isConfigAbnormal = computed(
  () => effectiveConfigStatus.value === 'corrupt' || effectiveConfigStatus.value === 'migrated_missing',
)

const effectiveWikiRoots = computed(() => {
  const fromAgent = agentInfo.value?.wikiRoots
  if (fromAgent !== undefined) return fromAgent.map(normalizeVaultRelPath).filter(Boolean)
  return (props.vaultConfigState?.config.wikiRoots || []).map(normalizeVaultRelPath).filter(Boolean)
})

const effectiveRawDirsOverview = computed(() => {
  const fromCfg = (props.vaultConfigState?.config.rawDirs || []).map(normalizeVaultRelPath).filter(Boolean)
  if (fromCfg.length > 0) return fromCfg
  const fromAgent = (agentInfo.value?.rawRoots || []).map(normalizeVaultRelPath).filter(Boolean)
  if (fromAgent.length > 0) return fromAgent
  const fallback = normalizeVaultRelPath(props.rawDir || '')
  return fallback ? [fallback] : []
})

const effectiveExcludeDirsOverview = computed(() => {
  const fromCfg = (props.vaultConfigState?.config.excludeDirs || []).map(normalizeVaultRelPath).filter(Boolean)
  if (fromCfg.length > 0) return fromCfg
  const fromAgent = (agentInfo.value?.excludeDirs || []).map(normalizeVaultRelPath).filter(Boolean)
  return fromAgent.length > 0 ? fromAgent : [...DEFAULT_CONFIG_EXCLUDES]
})

const effectiveHumanDirsOverview = computed(() => {
  const st = props.vaultConfigState
  if (!st) return []
  const cfg = st.config
  const rules = {
    excludeDirs: cfg.excludeDirs || [],
    rawDirs: cfg.rawDirs || [],
    wikiRoots: cfg.wikiRoots || [],
    humanDirs: cfg.humanDirs || [],
  }
  const seen = new Set<string>()
  const out: string[] = []
  const add = (p: string) => {
    const n = normalizeVaultRelPath(p)
    if (!n) return
    const key = n.toLowerCase()
    if (!seen.has(key)) {
      seen.add(key)
      out.push(n)
    }
  }
  for (const h of cfg.humanDirs || []) add(h)
  for (const top of st.topLevelDirs || []) {
    if (resolveVaultZone(top, rules) === 'human') add(top)
  }
  return out
})

const effectiveCaptureDirOverview = computed(
  () => normalizeVaultRelPath(props.vaultConfigState?.config.captureDir || props.captureDir || ''),
)

const effectiveClipsDirOverview = computed(
  () => normalizeVaultRelPath(props.vaultConfigState?.config.clipsDir || ''),
)

const vaultStatusPill = computed(() => {
  const st = props.vaultConfigState?.configStatus ?? effectiveConfigStatus.value
  const cfgPath = props.vaultConfigState?.configPath || '.wikra/config.json'
  if (st === 'configured') return { text: `已设置（${cfgPath}）`, tone: 'success' }
  if (st === 'sidecar') return { text: '只读浏览模式', tone: 'info' }
  if (st === 'corrupt') return { text: '配置文件无法读取', tone: 'error' }
  if (st === 'migrated_missing') return { text: '此前启用的配置文件已缺失', tone: 'error' }
  return { text: '默认文件夹结构', tone: '' }
})

const isMcpPaused = computed(
  () => isConfigAbnormal.value || effectiveWikiRoots.value.length === 0,
)

const skillCopyTargets = [
  { key: 'claude-skill', label: 'Claude Code', path: '~/.claude/skills/wikra-lookup/SKILL.md' },
  { key: 'agents-skill', label: 'Antigravity / 通用 Agent', path: '~/.agents/skills/wikra-lookup/SKILL.md' },
] as const

async function loadAgentIntegration() {
  if (!props.session) return
  loadingAgent.value = true
  agentError.value = null
  try {
    const info = await api.getAgentIntegration(props.session)
    agentInfo.value = info
    selectedRawAllow.value = [...(info.rawAllow || [])]
  } catch (err) {
    agentError.value = parseAppError(err)
  } finally {
    loadingAgent.value = false
  }
}

async function copyText(key: string, text: string) {
  if (!text) return
  try {
    await navigator.clipboard.writeText(text)
    copiedKey.value = key
    window.clearTimeout(copyResetTimer)
    copyResetTimer = window.setTimeout(() => {
      if (copiedKey.value === key) copiedKey.value = ''
    }, 2000)
  } catch {
    agentError.value = { safeMessage: '无法访问剪贴板，请手动选中复制。' }
  }
}

async function handleTestMcp() {
  if (!props.session || testingMcp.value || !agentInfo.value?.mcpExeExists) return
  testingMcp.value = true
  mcpTestResult.value = null
  mcpTestError.value = null
  try {
    mcpTestResult.value = await api.testMcpStdio(props.session)
  } catch (err) {
    mcpTestError.value = parseAppError(err)
  } finally {
    testingMcp.value = false
  }
}

async function handleExportSkill() {
  if (!props.session || exportingSkill.value) return
  exportingSkill.value = true
  skillFeedback.value = ''
  skillError.value = null
  try {
    const res = await api.exportVaultSkill(props.session)
    if (agentInfo.value) {
      agentInfo.value = { ...agentInfo.value, skillPath: res.path, skillExists: true }
    }
    skillFeedback.value = res.action === 'created'
      ? '已在知识库根目录生成 SKILL.md（技能名 wikra-lookup）。'
      : res.action === 'updated'
        ? '已更新知识库根目录 SKILL.md 的自动维护部分。'
        : '知识库根目录的 SKILL.md 已是最新版本，无需改动。'
  } catch (err) {
    skillError.value = parseAppError(err)
  } finally {
    exportingSkill.value = false
  }
}

function toggleRawAllowDir(path: string, checked: boolean) {
  const next = new Set(selectedRawAllow.value)
  if (checked) next.add(path)
  else next.delete(path)
  selectedRawAllow.value = Array.from(next)
  rawAllowFeedback.value = ''
  rawAllowError.value = null
}

async function handleSaveRawAllow() {
  if (!props.session || savingRawAllow.value) return
  savingRawAllow.value = true
  rawAllowFeedback.value = ''
  rawAllowError.value = null
  try {
    const saved = await api.setMcpRawAllow(props.session, selectedRawAllow.value)
    selectedRawAllow.value = [...saved]
    if (agentInfo.value) {
      agentInfo.value = { ...agentInfo.value, rawAllow: [...saved] }
    }
    rawAllowFeedback.value = saved.length === 0
      ? '已保存：外部 AI 仅可读取知识页，原文文件夹保持关闭。'
      : `已保存权限：允许外部 AI 读取 ${saved.length} 个原文文件夹。`
  } catch (err) {
    rawAllowError.value = parseAppError(err)
  } finally {
    savingRawAllow.value = false
  }
}

async function loadClipperStatus() {
  if (!props.desktop) return
  loadingClipper.value = true
  clipperError.value = null
  try {
    const status = await api.getClipperStatus()
    clipperStatus.value = status
    clipperEnabledDraft.value = status.enabled
    clipperPortDraft.value = status.port
  } catch (err) {
    clipperError.value = parseAppError(err)
  } finally {
    loadingClipper.value = false
  }
}

async function handleSaveClipperSettings() {
  if (clipperBusy.value) return
  const parsedPort = Math.round(Number(clipperPortDraft.value) || 0)
  if (parsedPort < 1024 || parsedPort > 65535) {
    clipperError.value = { safeMessage: '本地端口需在 1024 到 65535 之间。' }
    return
  }
  clipperBusy.value = true
  clipperError.value = null
  clipperFeedback.value = ''
  try {
    const status = await api.updateClipperSettings(clipperEnabledDraft.value, parsedPort)
    clipperStatus.value = status
    clipperEnabledDraft.value = status.enabled
    clipperPortDraft.value = status.port
    emit('settingsSaved', {
      ...props.settings,
      clipperEnabled: status.enabled,
      clipperPort: status.port,
    })
    clipperFeedback.value = status.enabled
      ? (status.boundPort
        ? `已应用：本地剪藏服务监听 127.0.0.1:${status.boundPort}。`
        : '已保存设置，请查看下方端口监听提示。')
      : '已停用浏览器剪藏本地接收服务。'
  } catch (err) {
    clipperError.value = parseAppError(err)
  } finally {
    clipperBusy.value = false
  }
}

async function handleRegisterProtocol() {
  if (clipperProtocolBusy.value) return
  clipperProtocolBusy.value = true
  clipperError.value = null
  clipperFeedback.value = ''
  try {
    const status = await api.registerWikraProtocol()
    clipperStatus.value = status
    clipperFeedback.value = '已为当前 Windows 账户绑定 wikra:// 唤醒协议（免管理员权限）。'
  } catch (err) {
    clipperError.value = parseAppError(err)
  } finally {
    clipperProtocolBusy.value = false
  }
}

async function handleUnregisterProtocol() {
  if (clipperProtocolBusy.value) return
  clipperProtocolBusy.value = true
  clipperError.value = null
  clipperFeedback.value = ''
  try {
    const status = await api.unregisterWikraProtocol()
    clipperStatus.value = status
    clipperFeedback.value = '已取消当前用户的 wikra:// 协议绑定。'
  } catch (err) {
    clipperError.value = parseAppError(err)
  } finally {
    clipperProtocolBusy.value = false
  }
}

async function handleCopyClipperToken() {
  if (clipperTokenBusy.value) return
  clipperTokenBusy.value = true
  clipperError.value = null
  clipperFeedback.value = ''
  try {
    const token = await api.copyClipperToken()
    await navigator.clipboard.writeText(token)
    await loadClipperStatus()
    clipperFeedback.value = '已将备用配对密钥复制到剪贴板，可粘贴到扩展的「手动配对」输入框中。'
  } catch (err) {
    clipperError.value = parseAppError(err)
  } finally {
    clipperTokenBusy.value = false
  }
}

async function handleResetClipperToken() {
  if (clipperTokenBusy.value) return
  if (!confirmResetToken.value) {
    confirmResetToken.value = true
    return
  }
  clipperTokenBusy.value = true
  confirmResetToken.value = false
  clipperError.value = null
  clipperFeedback.value = ''
  try {
    const status = await api.resetClipperToken()
    clipperStatus.value = status
    clipperFeedback.value = '已重置配对密钥；原有浏览器扩展需重新点击「一键连接 Wikra」完成配对。'
  } catch (err) {
    clipperError.value = parseAppError(err)
  } finally {
    clipperTokenBusy.value = false
  }
}

async function handleOpenExtensionFolder() {
  clipperError.value = null
  try {
    await api.openExtensionFolder()
  } catch (err) {
    clipperError.value = parseAppError(err)
  }
}

const modelIsLocal = computed(() => !modelEndpoint.value.trim() || isLoopbackUrl(modelEndpoint.value))
const ovIsLocal = computed(() => !ovEndpoint.value.trim() || isLoopbackUrl(ovEndpoint.value))

function syncFromProps() {
  theme.value = props.settings.theme === 'paper' ? 'paper' : 'slate'
  docWidth.value = props.settings.docWidth === 'full' ? 'full' : 'readable'
  allowNoteFulltextToModel.value = props.settings.allowNoteFulltextToModel
  quietOrganize.value = props.settings.quietOrganize
  autoOrganize.value = props.settings.autoOrganize
  autoSyncMemory.value = props.settings.autoSyncMemory
  bufferSeconds.value = props.settings.bufferSeconds
  generalError.value = null
  generalFeedback.value = ''
  modelFeedback.value = ''
  modelError.value = null
  ovFeedback.value = ''
  ovError.value = null
  rebuildMessage.value = ''
  rebuildError.value = null
  mcpTestResult.value = null
  mcpTestError.value = null
  skillFeedback.value = ''
  skillError.value = null
  rawAllowFeedback.value = ''
  rawAllowError.value = null
  copiedKey.value = ''
  clipperFeedback.value = ''
  clipperError.value = null
  confirmResetToken.value = false
}

async function loadIntegrations() {
  if (!props.session) return
  loadingIntegrations.value = true
  integrationsError.value = null
  try {
    const config = await api.getIntegrationsConfig(props.session)
    if (config.model) {
      modelEndpoint.value = config.model.endpoint
      modelName.value = config.model.model
      modelEnabled.value = config.model.enabled
    } else {
      modelEndpoint.value = ''
      modelName.value = ''
      modelEnabled.value = false
    }
    if (config.memory) {
      ovEndpoint.value = config.memory.baseUrl
      ovNamespace.value = config.memory.namespace
      ovEnabled.value = config.memory.enabled
      ovSyncResources.value = config.memory.syncResources
      ovCommitMemories.value = config.memory.commitMemories
    } else {
      ovEndpoint.value = 'http://127.0.0.1:1933'
      ovNamespace.value = 'default'
      ovEnabled.value = false
      ovSyncResources.value = true
      ovCommitMemories.value = true
    }
    modelSecret.value = ''
    ovSecret.value = ''
    modelCred.value = config.credentials.find((c) => c.slot === 'model')
    ovCred.value = config.credentials.find((c) => c.slot === 'memory')
    emit('integrationsUpdated', config)
  } catch (err) {
    integrationsError.value = parseAppError(err)
  } finally {
    loadingIntegrations.value = false
  }
}

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      syncFromProps()
      if (props.hotkey) hotkeyChoice.value = props.hotkey.id
      if (props.session) {
        void loadIntegrations()
        void loadAgentIntegration()
      }
      if (props.desktop) {
        void loadClipperStatus()
      }
    }
  },
  { immediate: true },
)

watch(
  () => props.hotkey,
  (h) => {
    if (h) hotkeyChoice.value = h.id
  },
  { immediate: true },
)

watch(
  () => [props.vaultConfigState?.revision, props.vaultConfigState?.configStatus] as const,
  () => {
    if (props.open && props.session) {
      mcpTestResult.value = null
      void loadAgentIntegration()
    }
  },
)

async function saveGeneralSettings() {
  if (savingGeneral.value) return
  savingGeneral.value = true
  generalError.value = null
  generalFeedback.value = ''
  try {
    const clampedBuf = Math.max(0, Math.min(300, Math.round(Number(bufferSeconds.value) || 0)))
    bufferSeconds.value = clampedBuf
    const saved = await api.saveAppSettings({
      theme: theme.value,
      docWidth: docWidth.value,
      allowNoteFulltextToModel: allowNoteFulltextToModel.value,
      quietOrganize: quietOrganize.value,
      autoOrganize: autoOrganize.value,
      autoSyncMemory: autoSyncMemory.value,
      bufferSeconds: clampedBuf,
    })
    emit('settingsSaved', saved)
    generalFeedback.value = '外观与整理偏好已保存。'
  } catch (err) {
    generalError.value = parseAppError(err)
  } finally {
    savingGeneral.value = false
  }
}

async function fetchRemoteModels() {
  if (!props.session || !modelEndpoint.value.trim() || loadingModels.value) return
  loadingModels.value = true
  modelError.value = null
  modelFeedback.value = ''
  try {
    const list = await api.listRemoteModels(
      props.session,
      modelEndpoint.value.trim(),
      modelSecret.value.trim() || undefined,
    )
    modelOptions.value = list
    if (!modelName.value.trim() && list.length > 0) {
      modelName.value = list[0]
    }
    modelFeedback.value = `已获取 ${list.length} 个可用模型，可在模型名称输入框下拉选择。`
  } catch (err) {
    modelError.value = parseAppError(err)
  } finally {
    loadingModels.value = false
  }
}

async function saveModel() {
  if (!props.session || modelBusy.value) return
  modelBusy.value = true
  modelError.value = null
  modelFeedback.value = ''
  try {
    await api.saveModelConfig(
      props.session,
      modelEndpoint.value.trim(),
      modelName.value.trim(),
      modelEnabled.value,
      modelSecret.value.trim() || undefined,
    )
    modelSecret.value = ''
    await loadIntegrations()
    modelFeedback.value = '模型配置已保存。'
  } catch (err) {
    modelError.value = parseAppError(err)
  } finally {
    modelBusy.value = false
  }
}

async function testSlot(slot: CredentialSlot) {
  if (!props.session) return
  if (slot === 'model') {
    if (modelBusy.value) return
    modelBusy.value = true
    modelError.value = null
    modelFeedback.value = ''
    try {
      modelFeedback.value = await api.testConnection(props.session, 'model')
    } catch (err) {
      modelError.value = parseAppError(err)
    } finally {
      modelBusy.value = false
    }
  } else {
    if (ovBusy.value) return
    ovBusy.value = true
    ovError.value = null
    ovFeedback.value = ''
    try {
      ovFeedback.value = await api.testConnection(props.session, 'memory')
    } catch (err) {
      ovError.value = parseAppError(err)
    } finally {
      ovBusy.value = false
    }
  }
}

async function saveMemory() {
  if (!props.session || ovBusy.value) return
  ovBusy.value = true
  ovError.value = null
  ovFeedback.value = ''
  try {
    await api.saveMemoryConfig(
      props.session,
      {
        baseUrl: ovEndpoint.value.trim(),
        namespace: ovNamespace.value.trim() || 'default',
        enabled: ovEnabled.value,
        syncResources: ovSyncResources.value,
        commitMemories: ovCommitMemories.value,
      },
      ovSecret.value.trim() || undefined,
    )
    ovSecret.value = ''
    await loadIntegrations()
    ovFeedback.value = 'OpenViking 配置已保存。'
  } catch (err) {
    ovError.value = parseAppError(err)
  } finally {
    ovBusy.value = false
  }
}

async function retrySyncMemory() {
  if (!props.session || ovBusy.value) return
  ovBusy.value = true
  ovError.value = null
  ovFeedback.value = ''
  try {
    const count = await api.retryMemorySync(props.session)
    ovFeedback.value = count > 0 ? `已将 ${count} 条历史未同步记录重新加入同步队列。` : '当前没有待重新同步的记录。'
  } catch (err) {
    ovError.value = parseAppError(err)
  } finally {
    ovBusy.value = false
  }
}

async function toggleCredentialLink(slot: CredentialSlot, linked: boolean) {
  if (!props.session) return
  try {
    await api.setCredential(props.session, slot, linked)
    await loadIntegrations()
    if (slot === 'model') modelFeedback.value = linked ? '已关联已存密钥。' : '已取消密钥关联。'
    else ovFeedback.value = linked ? '已关联已存密钥。' : '已取消密钥关联。'
  } catch (err) {
    if (slot === 'model') modelError.value = parseAppError(err)
    else ovError.value = parseAppError(err)
  }
}

async function handleRebuildIndex() {
  if (!props.session || rebuilding.value) return
  rebuilding.value = true
  rebuildError.value = null
  rebuildMessage.value = ''
  try {
    const res = await api.rebuildSearchIndex(props.session)
    rebuildMessage.value = `索引已更新：共索引 ${res.indexed} 篇文档${res.skipped ? `（跳过 ${res.skipped} 篇）` : ''}。`
    emit('indexRebuilt', res)
  } catch (err) {
    rebuildError.value = parseAppError(err)
  } finally {
    rebuilding.value = false
  }
}

function onKeydown(e: KeyboardEvent) {
  if (props.open && !props.vaultMappingOpen && e.key === 'Escape') {
    e.preventDefault()
    emit('close')
  }
}

onMounted(() => window.addEventListener('keydown', onKeydown))
onUnmounted(() => {
  window.removeEventListener('keydown', onKeydown)
  window.clearTimeout(copyResetTimer)
})
</script>

<template>
  <div v-if="open" class="overlay-layer" role="dialog" aria-modal="true" aria-label="设置" @click.self="emit('close')">
    <div class="modal-window">
      <div class="hud-head">
        <strong style="font-size:14px;">设置 · 外观、AI 模型与数据范围</strong>
        <button type="button" class="icon-btn" aria-label="关闭设置" @click="emit('close')">&times;</button>
      </div>

      <div class="modal-body">
        <!-- 1. Appearance & Reading Width -->
        <section class="setting-card">
          <strong>1. 外观与阅读宽度</strong>
          <div class="form-grid">
            <div class="field">
              <label for="set-theme">界面主题</label>
              <select id="set-theme" v-model="theme">
                <option value="slate">深色模式（默认）</option>
                <option value="paper">浅色模式</option>
              </select>
            </div>
            <div class="field">
              <label for="set-width">默认文档宽度</label>
              <select id="set-width" v-model="docWidth">
                <option value="readable">适读宽度（920px）</option>
                <option value="full">铺满整栏（宽屏满宽）</option>
              </select>
            </div>
            <div class="field">
              <label for="set-buffer-sec">随手记等待合并整理的时间（0–300 秒）</label>
              <input id="set-buffer-sec" v-model.number="bufferSeconds" type="number" min="0" max="300">
            </div>
            <div class="field" style="justify-content:flex-end;">
              <label style="display:flex;align-items:center;gap:6px;cursor:pointer;">
                <input v-model="autoOrganize" type="checkbox"> 随手记保存后自动交给 AI 整理
              </label>
              <label style="display:flex;align-items:center;gap:6px;cursor:pointer;">
                <input v-model="autoSyncMemory" type="checkbox"> 自动重推历史待同步记录到 OpenViking
              </label>
            </div>
          </div>
          <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;">
            <span class="hint">主题与文档宽度保存后会立即同步并记住。</span>
            <button type="button" class="btn primary sm" :disabled="savingGeneral" @click="saveGeneralSettings">
              {{ savingGeneral ? '保存中…' : '保存外观与偏好' }}
            </button>
          </div>
          <p v-if="generalFeedback" class="notice success" role="status">{{ generalFeedback }}</p>
          <ErrorNotice :error="generalError" />
        </section>

        <!-- 2. OpenAI-Compatible Model -->
        <section v-if="session" class="setting-card">
          <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;">
            <strong>2. AI 模型连接（OpenAI 兼容接口）</strong>
            <span class="pill success">API Key 仅存 Windows 凭据管理器</span>
          </div>

          <ErrorNotice v-if="integrationsError" :error="integrationsError" />

          <div class="form-grid">
            <div class="field full">
              <label for="set-model-url">接口地址（Base URL，支持任意 OpenAI 兼容服务或本机代理）</label>
              <input
                id="set-model-url"
                v-model="modelEndpoint"
                type="url"
                spellcheck="false"
                placeholder="http://127.0.0.1:3425/v1 或 https://api.example.com/v1"
              >
            </div>
            <div class="field">
              <label for="set-model-name">模型名称</label>
              <div class="field-row">
                <input
                  id="set-model-name"
                  v-model="modelName"
                  type="text"
                  spellcheck="false"
                  :list="modelOptions.length ? 'wikra-model-options' : undefined"
                  placeholder="例如：gpt-4.1-mini"
                >
                <button
                  type="button"
                  class="btn sm"
                  :disabled="loadingModels || !modelEndpoint.trim()"
                  @click="fetchRemoteModels"
                >{{ loadingModels ? '拉取中…' : '获取列表' }}</button>
              </div>
              <datalist v-if="modelOptions.length" id="wikra-model-options">
                <option v-for="m in modelOptions" :key="m" :value="m" />
              </datalist>
            </div>
            <div class="field">
              <label for="set-model-key">API Key（留空保留已有密钥）</label>
              <input
                id="set-model-key"
                v-model="modelSecret"
                type="password"
                autocomplete="off"
                :placeholder="modelCred?.state === 'linked' ? '••••••••（已安全保存）' : '公网服务必填，本机按需填写'"
              >
            </div>
          </div>

          <label style="display:flex;align-items:center;gap:6px;font-size:12.5px;cursor:pointer;">
            <input v-model="modelEnabled" type="checkbox"> 启用 AI 整理与知识问答
          </label>

          <div style="display:flex;flex-wrap:wrap;justify-content:space-between;align-items:center;gap:8px;font-size:12px;">
            <span :style="{ color: modelIsLocal ? 'var(--text-secondary)' : 'var(--warning)' }">
              {{ modelIsLocal
                ? '当前连的是本机地址；如果本机代理会转发到外部服务，请在下方确认发送范围。'
                : '注意：当前连的是远程服务，授权范围内的正文会发给该服务。' }}
            </span>
            <div style="display:flex;gap:6px;">
              <button type="button" class="btn sm" :disabled="modelBusy || loadingIntegrations" @click="testSlot('model')">
                测试连接
              </button>
              <button type="button" class="btn primary sm" :disabled="modelBusy || loadingIntegrations" @click="saveModel">
                {{ modelBusy ? '处理中…' : '保存模型配置' }}
              </button>
            </div>
          </div>

          <div v-if="modelCred" style="font-size:11.5px;color:var(--muted);display:flex;align-items:center;justify-content:space-between;gap:8px;">
            <span>密钥状态：{{ credentialLabels[modelCred.state] }}（<span class="mono">{{ modelCred.target }}</span>）</span>
            <button
              v-if="modelCred.state !== 'linked'"
              type="button"
              class="btn quiet xs"
              @click="toggleCredentialLink('model', true)"
            >使用已存密钥</button>
            <button
              v-else
              type="button"
              class="btn quiet xs"
              @click="toggleCredentialLink('model', false)"
            >取消关联</button>
          </div>
          <p v-if="modelFeedback" class="notice success" role="status">{{ modelFeedback }}</p>
          <ErrorNotice :error="modelError" />
        </section>

        <!-- 3. Local OpenViking Memory -->
        <section v-if="session" class="setting-card">
          <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;">
            <strong>3. 长期记忆服务（本地 OpenViking，可选）</strong>
            <span class="pill">{{ ovEnabled ? '已启用' : '纯本地模式' }}</span>
          </div>

          <div class="form-grid">
            <div class="field">
              <label for="set-ov-url">OpenViking 服务地址</label>
              <input id="set-ov-url" v-model="ovEndpoint" type="url" spellcheck="false" placeholder="http://127.0.0.1:1933">
            </div>
            <div class="field">
              <label for="set-ov-ns">分组名称（Namespace）</label>
              <input id="set-ov-ns" v-model="ovNamespace" type="text" spellcheck="false" placeholder="default">
            </div>
            <div class="field full">
              <label for="set-ov-key">OpenViking API Key（仅存 Windows 凭据管理器，留空保留现有密钥）</label>
              <input
                id="set-ov-key"
                v-model="ovSecret"
                type="password"
                autocomplete="off"
                :placeholder="ovCred?.state === 'linked' ? '••••••••（已安全保存）' : '按服务端要求填写'"
              >
            </div>
          </div>

          <div style="display:flex;flex-wrap:wrap;gap:14px;font-size:12.5px;">
            <label style="display:flex;align-items:center;gap:6px;cursor:pointer;">
              <input v-model="ovEnabled" type="checkbox"> 启用 OpenViking（问答时附带检索外部长期记忆）
            </label>
            <label style="display:flex;align-items:center;gap:6px;cursor:pointer;">
              <input v-model="ovSyncResources" type="checkbox"> 历史队列：同步摘要到资源区（当前自动整理不主动写入）
            </label>
            <label style="display:flex;align-items:center;gap:6px;cursor:pointer;">
              <input v-model="ovCommitMemories" type="checkbox"> 历史队列：抽取长期记忆（当前自动整理不主动写入）
            </label>
          </div>

          <p v-if="!ovIsLocal" style="font-size:12px;color:var(--warning);">
            注意：非本机地址可能是共享服务，请确认数据可见范围。
          </p>

          <div style="display:flex;justify-content:flex-end;gap:6px;">
            <button v-if="ovEnabled" type="button" class="btn sm" :disabled="ovBusy" @click="retrySyncMemory">
              重新同步失败的记录
            </button>
            <button type="button" class="btn sm" :disabled="ovBusy || loadingIntegrations" @click="testSlot('memory')">
              测试连接
            </button>
            <button type="button" class="btn primary sm" :disabled="ovBusy || loadingIntegrations" @click="saveMemory">
              {{ ovBusy ? '处理中…' : '保存 OpenViking 配置' }}
            </button>
          </div>
          <p v-if="ovFeedback" class="notice success" role="status">{{ ovFeedback }}</p>
          <ErrorNotice :error="ovError" />
        </section>

        <!-- 4. Unified Data Scope Matrix -->
        <section class="setting-card">
          <strong>4. 数据发送范围与安静整理偏好</strong>
          <table class="privacy-table">
            <thead>
              <tr>
                <th>数据类型</th>
                <th>发送给 AI 模型</th>
                <th>发送给 OpenViking</th>
                <th>外部 AI 工具（MCP）</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td>随手记原文</td>
                <td>
                  <label style="display:inline-flex;align-items:center;gap:5px;cursor:pointer;">
                    <input v-model="allowNoteFulltextToModel" type="checkbox"> 允许发送给 AI 整理
                  </label>
                </td>
                <td><span class="pill">当前不自动写入</span></td>
                <td><span class="pill">默认不公开</span></td>
              </tr>
              <tr>
                <td>收件箱收藏文章</td>
                <td>默认仅发标出的重点（可手动选整篇）</td>
                <td>当前不自动写入</td>
                <td>默认不公开</td>
              </tr>
              <tr>
                <td>整理后的知识页</td>
                <td>按问答或整理范围发送</td>
                <td>问答时只读检索</td>
                <td><span class="pill">默认只读开放</span></td>
              </tr>
            </tbody>
          </table>
          <div style="display:flex;flex-wrap:wrap;justify-content:space-between;align-items:center;gap:8px;">
            <label style="font-size:12px;color:var(--text-secondary);display:flex;align-items:center;gap:6px;cursor:pointer;">
              <input v-model="quietOrganize" type="checkbox">
              减少打扰模式：仅在明确观点冲突时提醒确认，常规更新静默完成
            </label>
            <button type="button" class="btn sm" :disabled="savingGeneral" @click="saveGeneralSettings">
              保存隐私与整理偏好
            </button>
          </div>
        </section>

        <!-- 5. Global Hotkey & Vault Management -->
        <section class="setting-card">
          <div class="row-between">
            <strong>5. 全局快捷键与当前知识库</strong>
            <span v-if="session" class="pill" :class="vaultStatusPill.tone">{{ vaultStatusPill.text }}</span>
          </div>
          <div class="form-grid">
            <div v-if="desktop" class="field">
              <label for="set-hotkey">随手记全局热键</label>
              <div class="field-row">
                <select id="set-hotkey" v-model="hotkeyChoice" :disabled="hotkeyBusy || !hotkey">
                  <option v-for="c in hotkey?.choices || []" :key="c.id" :value="c.id">{{ c.label }}</option>
                </select>
                <button
                  type="button"
                  class="btn sm"
                  :disabled="hotkeyBusy || !hotkey || (hotkey.active && hotkeyChoice === hotkey.id)"
                  @click="emit('hotkeyRequest', hotkeyChoice)"
                >{{ hotkeyBusy ? '应用中…' : '应用热键' }}</button>
              </div>
              <ErrorNotice v-if="hotkeyError" :error="hotkeyError" />
            </div>

            <div class="field">
              <label>当前知识库目录</label>
              <div class="field-row">
                <input type="text" :value="vaultRoot || '尚未打开目录'" readonly>
                <button type="button" class="btn sm" @click="emit('openOnboarding')">切换目录</button>
              </div>
            </div>
          </div>

          <div v-if="session" class="section-box" style="margin-top:2px;">
            <div class="row-between">
              <strong style="font-size:12.5px;">文件夹用途与存放位置</strong>
              <button
                type="button"
                class="btn sm"
                :class="isConfigAbnormal ? 'danger-outline' : 'primary'"
                @click="emit('openVaultMapping')"
              >{{ isConfigAbnormal ? '打开配置修复' : '设置文件夹用途' }}</button>
            </div>

            <div class="preview-grid">
              <div class="preview-cell">
                <span class="preview-cell-title">知识页文件夹（AI 可整理）</span>
                <div class="preview-chips">
                  <template v-if="effectiveWikiRoots.length > 0">
                    <span v-for="w in effectiveWikiRoots" :key="w" class="path-chip wiki">{{ w }}/</span>
                  </template>
                  <span v-else class="hint">尚未指定 · AI 不会改写任何文件夹</span>
                </div>
              </div>

              <div class="preview-cell">
                <span class="preview-cell-title">原文文件夹（只读，AI 不改写）</span>
                <div class="preview-chips">
                  <template v-if="effectiveRawDirsOverview.length > 0">
                    <span v-for="r in effectiveRawDirsOverview" :key="r" class="path-chip raw">{{ r }}/</span>
                  </template>
                  <span v-else class="hint">尚未指定</span>
                </div>
                <span v-if="effectiveCaptureDirOverview || effectiveClipsDirOverview" class="hint" style="font-size:11px;">
                  <template v-if="effectiveCaptureDirOverview">
                    随手记 → <code class="mono">{{ effectiveCaptureDirOverview }}/</code>
                  </template>
                  <template v-if="effectiveCaptureDirOverview && effectiveClipsDirOverview"> · </template>
                  <template v-if="effectiveClipsDirOverview">
                    剪藏 → <code class="mono">{{ effectiveClipsDirOverview }}/</code>
                  </template>
                </span>
              </div>

              <div class="preview-cell">
                <span class="preview-cell-title">个人自管文件夹</span>
                <div class="preview-chips">
                  <span
                    v-for="h in effectiveHumanDirsOverview.slice(0, 4)"
                    :key="h"
                    class="path-chip"
                  >{{ h }}/</span>
                  <span class="hint">
                    {{ effectiveHumanDirsOverview.length > 0 ? '及其他未指定文件夹' : '其他未指定的文件夹默认归个人自管，AI 不会改动' }}
                  </span>
                </div>
              </div>

              <div class="preview-cell">
                <span class="preview-cell-title">已忽略的文件夹</span>
                <div class="preview-chips">
                  <span v-for="ex in effectiveExcludeDirsOverview" :key="ex" class="path-chip exclude">{{ ex }}</span>
                </div>
              </div>
            </div>
          </div>

          <div
            v-if="session"
            style="padding-top:10px;border-top:1px solid var(--line-subtle);display:flex;align-items:center;justify-content:space-between;gap:8px;"
          >
            <span class="hint">如外部批量增删了本地 Markdown 文件，可手动重建全文检索索引。</span>
            <button type="button" class="btn sm" :disabled="rebuilding" @click="handleRebuildIndex">
              {{ rebuilding ? '正在重建…' : '重建全文索引' }}
            </button>
          </div>
          <p v-if="rebuildMessage" class="notice success" role="status">{{ rebuildMessage }}</p>
          <ErrorNotice :error="rebuildError" />
        </section>

        <!-- 6. External Agent Integration (Read-Only MCP & SKILL.md) -->
        <section v-if="session" class="setting-card">
          <div class="row-between">
            <strong>6. 给外部 AI 工具接入知识库（只读 MCP）</strong>
            <span class="pill" :class="isMcpPaused ? 'warning' : 'success'">
              {{ isMcpPaused ? '已暂停外部读取' : '只读本机访问 · 绝不改写知识库' }}
            </span>
          </div>

          <ErrorNotice v-if="agentError" :error="agentError" />

          <div v-if="loadingAgent && !agentInfo" class="hint">
            正在检测本地只读 MCP 服务与目录授权配置…
          </div>

          <template v-else-if="agentInfo">
            <!-- D1-A Paused / Abnormal Policy Banner -->
            <div v-if="isConfigAbnormal" class="notice error row-between" role="alert">
              <span style="flex:1 1 280px;">
                <strong>当前配置文件异常，已暂停外部读取（外部 AI 读不到任何文件，仅保留连接检测），请先修复文件夹设置。</strong>
              </span>
              <button
                type="button"
                class="btn danger-outline sm"
                @click="emit('openVaultMapping')"
              >打开配置修复</button>
            </div>

            <div v-else-if="effectiveWikiRoots.length === 0" class="notice warning row-between" role="status">
              <span style="flex:1 1 280px;">
                <strong>当前未设置知识页文件夹，已暂停外部读取（外部 AI 读不到任何文件）。</strong>
              </span>
              <button
                type="button"
                class="btn sm"
                @click="emit('openVaultMapping')"
              >去设置文件夹用途</button>
            </div>

            <!-- 6.1 Executable Probe & Local Handshake Self-Test -->
            <div class="mcp-status-box">
              <div class="row-between">
                <div class="row-flex">
                  <strong style="font-size:12.5px;">本地只读服务程序</strong>
                  <span class="pill" :class="agentInfo.mcpExeExists ? 'success' : 'warning'">
                    {{ agentInfo.mcpExeExists ? '已就绪' : '未找到程序' }}
                  </span>
                </div>
                <button
                  type="button"
                  class="btn sm"
                  :disabled="!agentInfo.mcpExeExists || testingMcp"
                  @click="handleTestMcp"
                >{{ testingMcp ? '正在测试连接…' : '测试本地连接' }}</button>
              </div>

              <div class="mono hint" style="word-break:break-all;">
                {{ agentInfo.mcpExePath }}
              </div>

              <p v-if="!agentInfo.mcpExeExists" class="notice" style="margin:0;">
                未在当前程序目录检测到 <code class="mono">wikra-mcp.exe</code>。请确认已将完整发布包中的
                <code class="mono">wikra-mcp.exe</code> 与 <code class="mono">wikra.exe</code> 放在同一文件夹后，重新打开设置页面检查。
              </p>

              <div v-if="mcpTestResult">
                <div v-if="mcpTestResult.ok" class="row-flex" role="status">
                  <span v-if="isMcpPaused" class="pill warning">
                    连接正常 · 协议 {{ mcpTestResult.protocolVersion || '已协商' }} · 已暂停外部读取（外部 AI 读不到任何文件）
                  </span>
                  <span v-else class="pill success">
                    连接正常 · 协议 {{ mcpTestResult.protocolVersion || '已协商' }} · 可用工具 {{ mcpTestResult.tools.length }} 个（开放 {{ effectiveWikiRoots.length }} 个知识页文件夹）
                  </span>
                </div>
                <div v-else class="notice error" role="alert" style="display:flex;flex-wrap:wrap;align-items:center;gap:8px;">
                  <span class="pill error">连接失败</span>
                  <span>{{ mcpTestResult.error || '未能连上本地服务，请检查程序权限或知识库文件夹是否可读。' }}</span>
                </div>
              </div>
              <ErrorNotice v-if="mcpTestError" :error="mcpTestError" />
            </div>

            <!-- 6.2 Multi-Client Snippets & One-Click Copy -->
            <div style="display:flex;flex-direction:column;gap:8px;">
              <div class="row-between">
                <strong style="font-size:12.5px;">外部工具配置片段</strong>
                <div class="segmented" style="flex:0 1 auto;">
                  <button
                    type="button"
                    :class="{ active: snippetTab === 'claudeCli' }"
                    @click="snippetTab = 'claudeCli'"
                  >Claude Code CLI</button>
                  <button
                    type="button"
                    :class="{ active: snippetTab === 'mcpJson' }"
                    @click="snippetTab = 'mcpJson'"
                  >Claude / Antigravity JSON</button>
                  <button
                    type="button"
                    :class="{ active: snippetTab === 'codexToml' }"
                    @click="snippetTab = 'codexToml'"
                  >Codex TOML</button>
                </div>
              </div>

              <div class="mcp-code-wrap">
                <div class="mcp-code-head">
                  <span>{{ snippetTitle }}</span>
                  <button
                    type="button"
                    class="btn xs"
                    :disabled="!activeSnippetText"
                    @click="copyText(`snippet-${snippetTab}`, activeSnippetText)"
                  >{{ copiedKey === `snippet-${snippetTab}` ? '已复制' : '一键复制' }}</button>
                </div>
                <pre class="mcp-code-pre mono">{{ activeSnippetText }}</pre>
              </div>
            </div>

            <!-- 6.3 SKILL.md Export & Install Guide -->
            <div style="padding-top:10px;border-top:1px solid var(--line-subtle);display:flex;flex-direction:column;gap:8px;">
              <div class="row-between">
                <div class="row-flex">
                  <strong style="font-size:12.5px;">外部 AI 使用说明（SKILL.md）</strong>
                  <span class="pill" :class="agentInfo.skillExists ? 'info' : ''">
                    {{ agentInfo.skillExists ? '已生成（知识库根目录）' : '尚未生成' }}
                  </span>
                </div>
                <button
                  type="button"
                  class="btn sm"
                  :disabled="exportingSkill"
                  @click="handleExportSkill"
                >{{ exportingSkill ? '正在生成…' : '生成 / 更新根目录 SKILL.md' }}</button>
              </div>

              <div class="hint" style="word-break:break-all;">
                导出路径：<span class="mono">{{ agentInfo.skillPath }}</span>（固定技能名 <span class="mono">wikra-lookup</span>，仅更新自动维护部分，不会改动你的手写内容）
              </div>

              <p v-if="skillFeedback" class="notice success" role="status">{{ skillFeedback }}</p>
              <ErrorNotice v-if="skillError" :error="skillError" />

              <div class="skill-install-box">
                <span style="color:var(--text-secondary);">
                  生成到知识库根目录后，外部 AI 不会自动扫描该文件。请按所用工具将其复制到对应技能目录（目录名需保持 <code class="mono">wikra-lookup</code>）：
                </span>
                <div v-for="target in skillCopyTargets" :key="target.key" class="skill-path-row">
                  <div class="row-flex" style="min-width:0;flex:1 1 220px;">
                    <span class="pill">{{ target.label }}</span>
                    <code class="mono">{{ target.path }}</code>
                  </div>
                  <button
                    type="button"
                    class="btn quiet xs"
                    @click="copyText(target.key, target.path)"
                  >{{ copiedKey === target.key ? '已复制' : '复制路径' }}</button>
                </div>
              </div>
            </div>

            <!-- 6.4 Raw Directory Allowlist (Hidden when MCP paused / D1-A) -->
            <div style="padding-top:10px;border-top:1px solid var(--line-subtle);display:flex;flex-direction:column;gap:10px;">
              <strong style="font-size:12.5px;">允许外部 AI 读取的原文文件夹</strong>

              <div v-if="isMcpPaused" class="notice" style="color:var(--muted);">
                完成知识页文件夹设置后，可在此按需开放指定原文文件夹给外部 AI。
              </div>

              <template v-else>
                <div class="notice" style="display:flex;flex-direction:column;gap:5px;">
                  <div class="row-flex">
                    <strong style="color:var(--text);">默认对外开放的知识页文件夹：</strong>
                    <span v-for="w in effectiveWikiRoots" :key="w" class="path-chip wiki">{{ w }}/</span>
                    <span class="hint">（含页内附带的原文引文）</span>
                  </div>
                  <span>
                    外部 AI 看不到未勾选的原文文件夹、个人自管文件夹、已忽略文件夹、<code class="mono">.wikra/</code>、草稿与密钥。勾选下方文件夹后，外部 AI 可检索、读取里面的原文，并在查证引文时看到原段前后各 1 段上下文（最多 1,200 字）。
                  </span>
                </div>

                <div v-if="agentInfo.rawDirs.length > 0" class="raw-allow-list">
                  <label
                    v-for="dir in agentInfo.rawDirs"
                    :key="dir.path"
                    class="raw-allow-item"
                    :class="{ checked: selectedRawAllow.includes(dir.path) }"
                  >
                    <input
                      type="checkbox"
                      :checked="selectedRawAllow.includes(dir.path)"
                      :disabled="savingRawAllow"
                      @change="toggleRawAllowDir(dir.path, ($event.target as HTMLInputElement).checked)"
                    >
                    <div style="min-width:0;display:flex;flex-direction:column;gap:4px;flex:1;">
                      <div class="row-flex">
                        <span class="mono" style="font-size:12px;font-weight:600;word-break:break-all;">{{ dir.path }}</span>
                        <span class="pill">{{ dir.fileCount }} 篇</span>
                        <span v-if="dir.isCaptureDir" class="pill warning">随手记文件夹</span>
                      </div>
                      <span class="hint">
                        {{ dir.isCaptureDir
                          ? '私人随手记 · 建议保持关闭'
                          : '原文文件夹 · 默认对外部 AI 不可见' }}
                      </span>
                    </div>
                  </label>
                </div>
                <p v-else class="hint">
                  当前原文文件夹下暂无可单独开放的子文件夹。
                </p>

                <div class="row-between">
                  <span class="hint">{{ rawAllowPolicySummary }}</span>
                  <button
                    type="button"
                    class="btn primary sm"
                    :disabled="savingRawAllow"
                    @click="handleSaveRawAllow"
                  >{{ savingRawAllow ? '正在保存…' : '保存文件夹权限' }}</button>
                </div>

                <p v-if="rawAllowFeedback" class="notice success" role="status">{{ rawAllowFeedback }}</p>
                <ErrorNotice v-if="rawAllowError" :error="rawAllowError" />
              </template>
            </div>
          </template>
        </section>

        <!-- Section 7: Web Clipper (Chrome / Edge Extension) -->
        <section class="setting-card">
          <div class="row-between">
            <h3>7. 浏览器网页剪藏（Chrome / Edge 扩展）</h3>
            <span
              v-if="clipperStatus"
              class="pill"
              :class="clipperStatus.listening ? 'success' : clipperStatus.enabled ? 'warning' : ''"
            >
              {{ clipperStatus.listening && clipperStatus.boundPort
                ? `监听中 · 127.0.0.1:${clipperStatus.boundPort}`
                : clipperStatus.enabled
                  ? '暂未监听'
                  : '已停用' }}
            </span>
          </div>
          <p class="hint">
            在 Chrome 或 Edge 中一键将网页正文或选中片段剪入当前知识库原文区，并自动打开 Wikra 收件箱开始划段与整理。仅监听本机地址（127.0.0.1），绝不对外网暴露。
          </p>

          <p v-if="!desktop" class="notice">
            浏览器剪藏本地接收与协议唤醒仅在桌面端应用中可用。
          </p>

          <template v-else>
            <p v-if="loadingClipper && !clipperStatus" class="hint">正在读取浏览器剪藏状态…</p>

            <template v-if="clipperStatus">
              <!-- 7.1 Loopback Service & Target Folder -->
              <div class="form-grid">
                <label class="toggle-line">
                  <input v-model="clipperEnabledDraft" type="checkbox" :disabled="clipperBusy">
                  <span>启用本机剪藏接收服务（仅限本机 127.0.0.1）</span>
                </label>

                <div class="row-between" style="flex-wrap:wrap;gap:10px;">
                  <div class="row-flex" style="gap:8px;">
                    <label for="clipper-port-input" class="hint" style="color:var(--text-secondary);">本地端口</label>
                    <input
                      id="clipper-port-input"
                      v-model.number="clipperPortDraft"
                      class="input mono"
                      type="number"
                      min="1024"
                      max="65535"
                      :disabled="clipperBusy"
                      style="width:110px;"
                    >
                    <button
                      type="button"
                      class="btn sm primary"
                      :disabled="clipperBusy"
                      @click="handleSaveClipperSettings"
                    >{{ clipperBusy ? '应用中…' : '应用设置' }}</button>
                  </div>

                  <div class="row-flex" style="gap:6px;">
                    <span class="hint">默认剪藏位置：</span>
                    <span class="path-chip raw">{{ effectiveClipsDirOverview || 'raw/clips' }}/</span>
                    <button
                      v-if="session"
                      type="button"
                      class="btn quiet xs"
                      @click="emit('openVaultMapping')"
                    >调整文件夹用途 →</button>
                  </div>
                </div>
              </div>

              <p v-if="clipperStatus.lastError" class="notice error">
                {{ clipperStatus.lastError }}
              </p>

              <!-- 7.2 wikra:// Cold-Start Protocol Wakeup -->
              <div class="mcp-status-box">
                <div class="row-between" style="flex-wrap:wrap;gap:8px;">
                  <div class="row-flex">
                    <strong style="font-size:12.5px;">自动唤醒 Wikra（wikra:// 协议）</strong>
                    <span
                      class="pill"
                      :class="clipperStatus.protocolRegistered && clipperStatus.protocolMatchesCurrentExe
                        ? 'success'
                        : clipperStatus.protocolRegistered
                          ? 'warning'
                          : ''"
                    >
                      {{ clipperStatus.protocolRegistered && clipperStatus.protocolMatchesCurrentExe
                        ? '已绑定 · 当前用户（免管理员权限）'
                        : clipperStatus.protocolRegistered
                          ? '程序路径已变更，请重新绑定'
                          : '未绑定' }}
                    </span>
                  </div>
                  <div class="row-flex">
                    <button
                      type="button"
                      class="btn sm"
                      :disabled="clipperProtocolBusy"
                      @click="handleRegisterProtocol"
                    >{{ clipperProtocolBusy ? '处理中…' : clipperStatus.protocolRegistered ? '更新协议绑定' : '一键绑定协议' }}</button>
                    <button
                      v-if="clipperStatus.protocolRegistered"
                      type="button"
                      class="btn quiet sm"
                      :disabled="clipperProtocolBusy"
                      @click="handleUnregisterProtocol"
                    >取消绑定</button>
                  </div>
                </div>
                <span class="hint">
                  点击扩展「剪藏并打开 Wikra」时，即使软件尚未运行也可自动启动并打开刚剪藏的文章；协议仅负责唤醒窗口，绝不直接写入文件。
                </span>
                <div v-if="clipperStatus.protocolTargetPath" class="hint" style="word-break:break-all;">
                  当前绑定程序：<span class="mono">{{ clipperStatus.protocolTargetPath }}</span>
                </div>
              </div>

              <!-- 7.3 Pairing & Windows Credential Manager Token -->
              <div class="mcp-status-box">
                <div class="row-between" style="flex-wrap:wrap;gap:8px;">
                  <div class="row-flex">
                    <strong style="font-size:12.5px;">扩展安全配对密钥</strong>
                    <span class="pill" :class="clipperStatus.tokenLinked ? 'info' : ''">
                      {{ clipperStatus.tokenLinked ? '已安全保存于 Windows 凭据管理器' : '首次配对时自动生成' }}
                    </span>
                  </div>
                  <div class="row-flex">
                    <button
                      type="button"
                      class="btn sm"
                      :disabled="clipperTokenBusy"
                      @click="handleCopyClipperToken"
                    >复制配对密钥（备用）</button>
                    <button
                      type="button"
                      class="btn sm"
                      :class="confirmResetToken ? 'danger' : 'quiet'"
                      :disabled="clipperTokenBusy"
                      @click="handleResetClipperToken"
                    >{{ confirmResetToken ? '确认重置（旧扩展将失效）' : '重置密钥' }}</button>
                    <button
                      v-if="confirmResetToken"
                      type="button"
                      class="btn quiet xs"
                      @click="confirmResetToken = false"
                    >取消</button>
                  </div>
                </div>
                <span class="hint">
                  在浏览器扩展弹窗中点击「一键连接 Wikra」，核对 6 位验证码即可完成免复制配对。桌面端密钥保存在 Windows 凭据管理器，配对后浏览器端会将其存放在扩展本地存储（<code class="mono">chrome.storage.local</code>，不同步至云端），绝不写入知识库文件。
                </span>
              </div>

              <!-- 7.4 Unpacked Chrome / Edge Extension Install Guide -->
              <div class="skill-install-box">
                <strong style="font-size:12.5px;color:var(--text);">在 Chrome / Edge 中加载剪藏扩展（3 步）</strong>
                <ol class="clipper-steps">
                  <li>在浏览器地址栏打开 <code class="mono">chrome://extensions</code>（或 Edge 打开 <code class="mono">edge://extensions</code>）。</li>
                  <li>开启页面右上角的「开发者模式」。</li>
                  <li>点击「加载已解压的扩展程序」，选择下方扩展目录即可完成安装。</li>
                </ol>
                <div class="skill-path-row">
                  <div class="row-flex" style="min-width:0;flex:1 1 220px;">
                    <span class="pill" :class="clipperStatus.extensionDirExists ? 'success' : 'warning'">
                      {{ clipperStatus.extensionDirExists ? '扩展包就绪' : '未找到已解压扩展目录' }}
                    </span>
                    <code class="mono" style="word-break:break-all;">{{ clipperStatus.extensionDirPath }}</code>
                  </div>
                  <div class="row-flex">
                    <button
                      type="button"
                      class="btn sm"
                      :disabled="!clipperStatus.extensionDirExists"
                      @click="handleOpenExtensionFolder"
                    >打开扩展目录</button>
                    <button
                      type="button"
                      class="btn quiet xs"
                      @click="copyText('clipper-ext-dir', clipperStatus.extensionDirPath)"
                    >{{ copiedKey === 'clipper-ext-dir' ? '已复制' : '复制路径' }}</button>
                  </div>
                </div>
                <span v-if="!clipperStatus.extensionDirExists" class="hint">
                  如使用独立桌面包运行，可将配套 <code class="mono">wikra-web-clipper-mv3.zip</code> 解压后加载，或在源码 <code class="mono">browser-extension/</code> 目录运行 <code class="mono">npm run build</code> 生成。
                </span>
              </div>

              <p v-if="clipperFeedback" class="notice success" role="status">{{ clipperFeedback }}</p>
            </template>

            <ErrorNotice v-if="clipperError" :error="clipperError" />
          </template>
        </section>
      </div>

      <div class="hud-foot">
        <span style="font-size:12px;color:var(--muted);">文件夹设置保存在 .wikra/ 目录，绝不改动你的原始笔记</span>
        <button type="button" class="btn primary sm" @click="emit('close')">完成</button>
      </div>
    </div>
  </div>
</template>
