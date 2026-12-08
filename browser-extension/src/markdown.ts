function oneLine(input: string): string {
  return input.replace(/[\r\n]+/g, ' ').replace(/\s+/g, ' ').trim()
}

function yamlQuote(value: string): string {
  return JSON.stringify(oneLine(value))
}

export function localIsoDate(now = new Date()): string {
  const y = now.getFullYear()
  const m = String(now.getMonth() + 1).padStart(2, '0')
  const d = String(now.getDate()).padStart(2, '0')
  return `${y}-${m}-${d}`
}

export function countReadableWords(text: string): number {
  const cleaned = text
    .replace(/```[\s\S]*?```/g, ' ')
    .replace(/`[^`]*`/g, ' ')
    .replace(/!\[[^\]]*\]\([^)]*\)/g, ' ')
    .replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
    .replace(/[#>*_~\-|]/g, ' ')
  const cjk = (cleaned.match(/[\u3400-\u9FFF\uF900-\uFAFF]/g) || []).length
  const latin = (cleaned.replace(/[\u3400-\u9FFF\uF900-\uFAFF]/g, ' ').match(/[A-Za-z0-9]+/g) || []).length
  return cjk + latin
}

export function formatObsidianClipMarkdown(params: {
  title: string
  url: string
  author?: string | null
  published?: string | null
  tags: string[]
  note?: string | null
  markdown: string
}): string {
  const cleanTitle = oneLine(params.title) || '未命名网页剪藏'
  const lines: string[] = [
    '---',
    `title: ${yamlQuote(cleanTitle)}`,
    `source: ${yamlQuote(params.url)}`,
  ]
  const author = params.author ? oneLine(params.author) : ''
  if (author) {
    lines.push(`author: ${yamlQuote(author)}`)
  }
  const published = params.published ? oneLine(params.published) : ''
  if (published) {
    lines.push(`published: ${yamlQuote(published)}`)
  }
  lines.push(`created: ${localIsoDate()}`)

  const seen = new Set<string>()
  const cleanTags: string[] = []
  for (const raw of params.tags) {
    const t = oneLine(raw).replace(/^#+/, '').trim()
    if (!t) continue
    const key = t.toLowerCase()
    if (!seen.has(key)) {
      seen.add(key)
      cleanTags.push(t)
    }
  }
  lines.push('tags:')
  if (cleanTags.length === 0) {
    lines.push('  - clippings')
  } else {
    for (const tag of cleanTags) {
      lines.push(`  - ${yamlQuote(tag)}`)
    }
  }
  lines.push('---', '', `# ${cleanTitle}`, '')

  const note = (params.note || '').trim()
  if (note) {
    const noteLines = note.split(/\r?\n/)
    noteLines.forEach((line, idx) => {
      lines.push(idx === 0 ? `> 批注：${line.trimEnd()}` : `> ${line.trimEnd()}`)
    })
    lines.push('')
  }

  const trimmedBody = params.markdown.trim()
  const expectedH1 = `# ${cleanTitle}`
  const bodyLines = trimmedBody.split(/\r?\n/)
  const finalBody =
    bodyLines[0]?.trim() === expectedH1
      ? bodyLines.slice(1).join('\n').trimStart()
      : trimmedBody

  lines.push(finalBody)
  return `${lines.join('\n').trimEnd()}\n`
}

export function buildSafeMarkdownFilename(title: string): string {
  const stem = oneLine(title)
    .replace(/[<>:"/\\|?*\x00-\x1f]/g, '-')
    .replace(/-+/g, '-')
    .replace(/^[.\-\s]+|[.\-\s]+$/g, '')
    .slice(0, 64)
  return `${localIsoDate()}-${stem || 'wikra-clip'}.md`
}

export function generateRequestId(): string {
  const bytes = new Uint8Array(16)
  crypto.getRandomValues(bytes)
  return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('')
}
