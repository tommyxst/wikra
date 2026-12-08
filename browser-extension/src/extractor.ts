import Defuddle, { createMarkdownContent } from 'defuddle/full'
import { countReadableWords } from './markdown'
import type { ExtractionResult } from './types'

const LAZY_IMG_ATTRS = [
  'data-src',
  'data-original',
  'data-actualsrc',
  'data-lazy-src',
  'data-original-src',
  'data-url',
]

function resolveAbsoluteUrl(raw: string | null, base: string): string | null {
  if (!raw) return null
  const trimmed = raw.trim()
  if (!trimmed || trimmed.startsWith('javascript:') || trimmed.startsWith('data:')) {
    return null
  }
  try {
    return new URL(trimmed, base).href
  } catch {
    return null
  }
}

function preprocessNodeTree(root: ParentNode, baseUrl: string) {
  root.querySelectorAll('script, style, noscript, iframe, svg[aria-hidden="true"]').forEach((el) => {
    el.remove()
  })

  // Normalize lazy-loaded images (WeChat, Zhihu, Juejin, CSDN, Substack, etc.)
  root.querySelectorAll('img').forEach((img) => {
    let chosen: string | null = null
    for (const attr of LAZY_IMG_ATTRS) {
      const candidate = img.getAttribute(attr)
      if (candidate && candidate.trim() && !candidate.startsWith('data:')) {
        chosen = candidate
        break
      }
    }
    const currentSrc = img.getAttribute('src')
    const rawUrl = chosen || currentSrc
    const abs = resolveAbsoluteUrl(rawUrl, baseUrl)
    if (abs) {
      img.setAttribute('src', abs)
    } else if (!currentSrc || currentSrc.startsWith('data:image/svg+xml')) {
      img.remove()
    }
  })

  root.querySelectorAll('a[href]').forEach((a) => {
    const abs = resolveAbsoluteUrl(a.getAttribute('href'), baseUrl)
    if (abs) {
      a.setAttribute('href', abs)
    }
  })

  // WeChat official account articles hide #js_content via inline style until script executes.
  const wxContent = root.querySelector('#js_content') as HTMLElement | null
  if (wxContent) {
    wxContent.style.visibility = 'visible'
    wxContent.style.opacity = '1'
  }
}

function extractSelectionMarkdown(baseUrl: string): { markdown: string; preview: string } {
  const sel = window.getSelection()
  if (!sel || sel.rangeCount === 0 || sel.isCollapsed) {
    return { markdown: '', preview: '' }
  }
  const plain = sel.toString().trim()
  if (!plain) {
    return { markdown: '', preview: '' }
  }
  const container = document.createElement('div')
  for (let i = 0; i < sel.rangeCount; i += 1) {
    container.appendChild(sel.getRangeAt(i).cloneContents())
  }
  preprocessNodeTree(container, baseUrl)
  let md = ''
  try {
    md = createMarkdownContent(container.innerHTML, baseUrl).trim()
  } catch {
    md = plain
  }
  if (!md) md = plain
  const preview = plain.replace(/\s+/g, ' ').slice(0, 140)
  return { markdown: md, preview }
}

function fallbackSiteContainer(doc: Document): Element | null {
  const selectors = [
    '#js_content',
    '.Post-RichTextContainer',
    '.RichContent-inner',
    '#article_content',
    '.markdown-body',
    'article',
    'main',
  ]
  for (const sel of selectors) {
    const el = doc.querySelector(sel)
    if (el && (el.textContent || '').trim().length >= 80) {
      return el
    }
  }
  return null
}

function normalizeDateCandidate(raw: string | null | undefined): string | null {
  if (!raw) return null
  const trimmed = raw.trim()
  if (!trimmed) return null
  const iso = trimmed.match(/(\d{4}-\d{2}-\d{2})/)
  if (iso) return iso[1]
  const parsed = Date.parse(trimmed)
  if (!Number.isNaN(parsed)) {
    const d = new Date(parsed)
    return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
  }
  return trimmed.slice(0, 32)
}

function runExtraction(): ExtractionResult {
  const pageUrl = window.location.href
  const baseUrl = document.baseURI || pageUrl
  let domain = ''
  try {
    domain = new URL(pageUrl).hostname
  } catch {
    domain = ''
  }

  // Detect browser built-in PDF viewer pages.
  if (document.contentType === 'application/pdf') {
    return {
      ok: false,
      restricted: true,
      restrictedReason: '当前页面是浏览器内嵌 PDF 视图，暂不支持自动提取正文，可仅收藏网址或手动粘贴摘录。',
      url: pageUrl,
      domain,
      title: document.title || domain || 'PDF 文档',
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

  const selection = extractSelectionMarkdown(baseUrl)

  const clonedDoc = document.cloneNode(true) as Document
  preprocessNodeTree(clonedDoc, baseUrl)

  let title = (document.title || '').trim()
  let author: string | null = null
  let published: string | null = null
  let fullMarkdown = ''

  try {
    const defuddle = new Defuddle(clonedDoc, {
      url: pageUrl,
      markdown: true,
      useAsync: false,
    })
    const result = defuddle.parse()
    if (result.title && result.title.trim()) {
      title = result.title.trim()
    }
    if (result.author && result.author.trim()) {
      author = result.author.trim()
    }
    published = normalizeDateCandidate(result.published)
    fullMarkdown = (result.contentMarkdown || result.content || '').trim()
  } catch {
    fullMarkdown = ''
  }

  // Fallback for sites where Defuddle yields minimal output (e.g. heavily scripted WeChat/Zhihu pages)
  if (countReadableWords(fullMarkdown) < 30) {
    const container = fallbackSiteContainer(clonedDoc)
    if (container) {
      try {
        const fallbackMd = createMarkdownContent(container.innerHTML, baseUrl).trim()
        if (countReadableWords(fallbackMd) > countReadableWords(fullMarkdown)) {
          fullMarkdown = fallbackMd
        }
      } catch {
        const text = (container.textContent || '').trim()
        if (text.length > fullMarkdown.length) {
          fullMarkdown = text
        }
      }
    }
  }

  // WeChat specific author / title fallbacks
  if (!author) {
    const wxAuthor = document.querySelector('#js_name, .rich_media_meta_nickname, meta[name="author"]')
    const candidate =
      wxAuthor instanceof HTMLMetaElement ? wxAuthor.content : wxAuthor?.textContent
    if (candidate && candidate.trim()) {
      author = candidate.trim()
    }
  }
  if (!published) {
    const pubMeta = document.querySelector(
      'meta[property="article:published_time"], meta[name="publishdate"], #publish_time',
    )
    const candidate =
      pubMeta instanceof HTMLMetaElement ? pubMeta.content : pubMeta?.textContent
    published = normalizeDateCandidate(candidate)
  }

  if (!title) {
    const h1 = document.querySelector('h1')?.textContent?.trim()
    title = h1 || domain || '未命名网页'
  }

  const fullWordCount = countReadableWords(fullMarkdown)
  const selectionWordCount = countReadableWords(selection.markdown)
  const hasSelection = selection.markdown.trim().length > 0
  const hasFull = fullMarkdown.trim().length > 0

  return {
    ok: hasFull || hasSelection,
    url: pageUrl,
    domain,
    title,
    author,
    published,
    fullMarkdown,
    selectionMarkdown: selection.markdown,
    selectionPreview: selection.preview,
    fullWordCount,
    selectionWordCount,
    hasSelection,
  }
}

;(globalThis as unknown as Record<string, unknown>).__wikraExtractPage = runExtraction
