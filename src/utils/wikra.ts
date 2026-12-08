import type { DocWidthMode, ThemeName, VaultConfigStatus, VaultZone } from '../m2'

export function isLoopbackUrl(url: string): boolean {
  return /^https?:\/\/(127\.0\.0\.1|localhost|\[::1\])(?::\d+)?(\/|$)/i.test(url.trim())
}

export function formatCountdown(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds))
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`
}

export function shortDate(value: string | null | undefined): string {
  if (!value) return '未记录'
  const clean = value.trim()
  const isoMatch = clean.match(/^(\d{4})-(\d{2}-\d{2})/)
  if (isoMatch) return isoMatch[2]
  return clean.slice(0, 16)
}

export const WIKRA_PREFS_STORAGE_KEY = 'wikra-ui-prefs-v2'

export function opKindLabel(op: string): string {
  switch (op) {
    case 'create_page':
      return '新建'
    case 'append_section':
      return '追加'
    case 'replace_section':
      return '替换章节'
    case 'add_link':
      return '添加关联链接'
    case 'set_frontmatter_key':
      return '补充别名'
    case 'fill_frontmatter':
      return '更新页面属性'
    default:
      return '更新'
  }
}

export function changesetStatusLabel(status: string): string {
  switch (status) {
    case 'applied':
      return '已完成'
    case 'partial':
      return '含待确认项'
    case 'partially_reverted':
      return '已部分撤销'
    case 'reverted':
      return '已撤销'
    case 'noop':
      return '暂无需写入'
    default:
      return '整理记录'
  }
}

export function changesetStatusTone(status: string): string {
  switch (status) {
    case 'applied':
      return 'success'
    case 'partial':
      return 'warning'
    case 'partially_reverted':
      return 'info'
    case 'noop':
      return 'info'
    default:
      return ''
  }
}

export function pendingReasonLabel(reason: string): string {
  const r = reason.trim()
  if (!r) return '需人工确认'
  const lower = r.toLowerCase()
  if (lower.includes('replace_section') || r.includes('替换')) return '替换已有章节'
  if (lower.includes('wikra-core') || lower.includes('decision') || r.includes('决策') || r.includes('核心')) return '核心决策页'
  if (lower.includes('conflict') || r.includes('冲突') || r.includes('分歧')) return '存在观点分歧'
  if (lower.includes('uncertain') || r.includes('不确定')) return '结论待核实'
  if (lower.includes('thin') || r.includes('单薄')) return '内容较少'
  if (lower.includes('heading') || lower.includes('h2') || r.includes('同名')) return '章节标题重复'
  if (lower.includes('hash') || lower.includes('modified') || r.includes('变动')) return '原文有改动'
  if (lower.includes('batch') || lower.includes('15') || r.includes('批量')) return '涉及页面较多'
  return r
}

export function lintRuleLabel(rule: string): string {
  switch (rule) {
    case 'broken_link':
      return '失效链接'
    case 'missing_source':
    case 'quote_mismatch':
      return '引用异常'
    case 'structure_blocked':
      return '语法块未闭合'
    case 'broken_anchor':
      return '小节标题不存在'
    case 'ambiguous_name':
      return '重名链接'
    case 'stale_conflict_marker':
      return '旧冲突标记未清理'
    case 'index_drift':
      return '总目录待更新'
    case 'orphan':
      return '尚未关联'
    case 'thin_page':
      return '内容较少'
    case 'semantic_duplicate':
      return '疑似重复内容'
    case 'semantic_contradiction':
      return '疑似观点分歧'
    default:
      return '检查提醒'
  }
}

export function shortChangesetId(id: string): string {
  return id.length > 8 ? id.slice(0, 8) : id
}

export function applyBodyPreferences(theme: ThemeName, docWidth: DocWidthMode) {
  const safeTheme: ThemeName = theme === 'paper' ? 'paper' : 'slate'
  const safeWidth: DocWidthMode = docWidth === 'full' ? 'full' : 'readable'
  document.body.dataset.theme = safeTheme
  document.body.dataset.width = safeWidth
  if (!document.body.dataset.density) {
    document.body.dataset.density = 'standard'
  }
  try {
    window.localStorage.setItem(WIKRA_PREFS_STORAGE_KEY, JSON.stringify({ theme: safeTheme, docWidth: safeWidth }))
  } catch {
    // Ignore storage quota / sandbox restrictions.
  }
}

export function readCachedPreferences(): { theme: ThemeName; docWidth: DocWidthMode } {
  try {
    const raw = window.localStorage.getItem(WIKRA_PREFS_STORAGE_KEY)
    if (raw) {
      const parsed = JSON.parse(raw) as { theme?: string; docWidth?: string }
      return {
        theme: parsed.theme === 'paper' ? 'paper' : 'slate',
        docWidth: parsed.docWidth === 'full' ? 'full' : 'readable',
      }
    }
  } catch {
    // Fallback to defaults.
  }
  return { theme: 'slate', docWidth: 'readable' }
}

export function isUserTypingInEditor(): boolean {
  const active = document.activeElement
  if (!active || active === document.body) return false
  if (active.tagName === 'INPUT' || active.tagName === 'TEXTAREA') return true
  if ((active as HTMLElement).isContentEditable) return true
  return Boolean(active.closest('.cm-editor'))
}

export interface ParsedWikiBody {
  leadMarkdown: string
  sections: { heading: string; body: string }[]
  protectedText: string
}

const PROTECT_BLOCK_RE = /<!--\s*(?:wikra|fmd)-protect:start\s*-->([\s\S]*?)<!--\s*(?:wikra|fmd)-protect:end\s*-->/i
const FOOTNOTE_DEF_LINE_RE = /^\[\^[^\]]+\]:.*$/gm

/**
 * Strips YAML frontmatter, separates the protected "我的理解" block and footnote definitions,
 * and splits remaining content into H2 sections so active recall can mask each section cleanly
 * while still rendering all Markdown through the hardened MarkdownPreview component.
 */
export function parseWikiBodyForView(rawBody: string): ParsedWikiBody {
  let body = rawBody.replace(/^\uFEFF/, '').replaceAll('\r\n', '\n')

  if (body.startsWith('---\n')) {
    const end = body.indexOf('\n---', 4)
    if (end >= 0) {
      const afterClose = end + 4
      if (afterClose >= body.length || body[afterClose] === '\n') {
        body = body.slice(afterClose).replace(/^\n/, '')
      }
    }
  }

  // Remove top-level H1 if it duplicates the title header row
  body = body.replace(/^#\s+[^\n]+\n+/, '')

  let protectedText = ''
  const protectMatch = body.match(PROTECT_BLOCK_RE)
  if (protectMatch) {
    protectedText = protectMatch[1]
      .replace(/^\s*##\s*我的理解\s*\n*/i, '')
      .trim()
    body = body.replace(PROTECT_BLOCK_RE, '').trim()
  }

  // Strip standalone footnote definitions because WikiDocumentView renders structured footnotes
  body = body.replace(FOOTNOTE_DEF_LINE_RE, '').replace(/\n{3,}/g, '\n\n').trim()

  const lines = body.split('\n')
  const leadLines: string[] = []
  const sections: { heading: string; body: string }[] = []
  let current: { heading: string; lines: string[] } | null = null
  let inFence = false

  for (const line of lines) {
    if (/^\s*```/.test(line)) inFence = !inFence
    if (!inFence && /^##\s+/.test(line)) {
      if (current) {
        sections.push({ heading: current.heading, body: current.lines.join('\n').trim() })
      }
      current = { heading: line.replace(/^##\s+/, '').trim(), lines: [] }
    } else if (current) {
      current.lines.push(line)
    } else {
      leadLines.push(line)
    }
  }
  if (current) {
    sections.push({ heading: current.heading, body: current.lines.join('\n').trim() })
  }

  return {
    leadMarkdown: leadLines.join('\n').trim(),
    sections,
    protectedText,
  }
}

export const SYSTEM_EXCLUDE_DIRS = ['.wikra', '.flash-marking-down', '.git', '.obsidian', '.trash'] as const
export const DEFAULT_CONFIG_EXCLUDES = ['.git', '.obsidian', '.trash'] as const

const WIN_RESERVED_DEVICE_RE = /^(?:con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/i

export function normalizeVaultRelPath(input: string): string {
  const cleaned = String(input || '')
    .trim()
    .replaceAll('\\', '/')
    .replace(/^\.\/+/, '')
    .replace(/^\/+/, '')
    .replace(/\/{2,}/g, '/')
    .replace(/\/+$/, '')
  return cleaned === '.' ? '' : cleaned
}

export function validateVaultRelPath(input: string): string | null {
  const raw = String(input || '').trim()
  if (!raw) return null
  if (/^[a-zA-Z]:/.test(raw) || raw.startsWith('\\\\') || raw.startsWith('//') || raw.startsWith('/')) {
    return '请填写知识库内的相对路径，不要使用盘符或绝对路径'
  }
  const normalized = raw.replaceAll('\\', '/')
  if (normalized.includes(':')) {
    return '路径中包含不支持的字符（:）'
  }
  const segments = normalized.split('/').filter((s) => s.length > 0 && s !== '.')
  for (const seg of segments) {
    if (seg === '..') {
      return '请填写知识库内部的文件夹路径，不能包含 ..'
    }
    const lower = seg.toLowerCase()
    if (lower === '.wikra' || lower === '.flash-marking-down') {
      return '不能使用软件自带的隐藏配置目录（.wikra）'
    }
    if (WIN_RESERVED_DEVICE_RE.test(seg)) {
      return `文件夹名「${seg}」是 Windows 系统保留字，请换个名字`
    }
  }
  return null
}

export function matchesVaultPrefix(targetPath: string, dirPath: string): boolean {
  const t = normalizeVaultRelPath(targetPath).toLowerCase()
  const d = normalizeVaultRelPath(dirPath).toLowerCase()
  if (!t || !d) return false
  return t === d || t.startsWith(`${d}/`)
}

export interface VaultZoneRules {
  excludeDirs: string[]
  rawDirs: string[]
  wikiRoots: string[]
  humanDirs: string[]
}

/**
 * Unified 4-zone classifier strictly implementing:
 * Exclude > Raw > LPM(Wiki, Human) > Human
 * Case-insensitive full-segment prefix matching; equal-length tie conservatively chooses Human.
 */
export function resolveVaultZone(targetPath: string, rules: VaultZoneRules): VaultZone | null {
  const t = normalizeVaultRelPath(targetPath)
  if (!t) return null

  for (const sysDir of SYSTEM_EXCLUDE_DIRS) {
    if (matchesVaultPrefix(t, sysDir)) return 'exclude'
  }
  for (const ex of rules.excludeDirs) {
    if (matchesVaultPrefix(t, ex)) return 'exclude'
  }
  for (const raw of rules.rawDirs) {
    if (matchesVaultPrefix(t, raw)) return 'raw'
  }

  let bestLen = -1
  let bestZone: VaultZone = 'human'
  for (const w of rules.wikiRoots) {
    const nw = normalizeVaultRelPath(w)
    if (nw && matchesVaultPrefix(t, nw) && nw.length > bestLen) {
      bestLen = nw.length
      bestZone = 'wiki'
    }
  }
  for (const h of rules.humanDirs) {
    const nh = normalizeVaultRelPath(h)
    if (nh && matchesVaultPrefix(t, nh) && nh.length >= bestLen) {
      bestLen = nh.length
      bestZone = 'human'
    }
  }
  return bestZone
}

export function localIsoDate(date = new Date()): string {
  const y = date.getFullYear()
  const m = String(date.getMonth() + 1).padStart(2, '0')
  const d = String(date.getDate()).padStart(2, '0')
  return `${y}-${m}-${d}`
}

export interface NewPagePathOptions {
  newPageDir?: string | null
  conceptDir?: string | null
  wikiRoots?: string[]
  configStatus?: VaultConfigStatus
}

export function resolveDefaultNewPageDir(options?: NewPagePathOptions): string {
  if (!options) return 'wiki/concepts'
  const conceptDir = normalizeVaultRelPath(options.conceptDir || '')
  if (conceptDir) return conceptDir
  const newPageDir = normalizeVaultRelPath(options.newPageDir || '')
  if (newPageDir) return newPageDir
  const roots = (options.wikiRoots || []).map(normalizeVaultRelPath).filter(Boolean)
  if (options.configStatus === 'standard_default' && roots.includes('wiki')) {
    return 'wiki/concepts'
  }
  if (roots.length > 0) {
    return roots[0] === 'wiki' && !options.configStatus ? 'wiki/concepts' : roots[0]
  }
  return ''
}

export function slugifyMarkdownPath(input: string, options?: NewPagePathOptions): string {
  const trimmed = input.trim().replaceAll('\\', '/').replace(/^\.\/+/, '').replace(/^\/+/, '')
  if (!trimmed) return ''
  if (trimmed.includes('/')) {
    const segments = trimmed
      .split('/')
      .map((seg) => seg.trim().replace(/[<>:"|?*]/g, '-'))
      .filter(Boolean)
    if (!segments.length) return ''
    const joined = segments.join('/')
    return /\.md$/i.test(joined) ? joined : `${joined}.md`
  }
  const safe = trimmed.replace(/[<>:"|?*]/g, '-').replace(/\s+/g, '-')
  const fileName = /\.md$/i.test(safe) ? safe : `${safe}.md`
  const baseDir = resolveDefaultNewPageDir(options)
  return baseDir ? `${baseDir}/${fileName}` : fileName
}
