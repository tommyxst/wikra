import { startCompletion } from '@codemirror/autocomplete'
import { redo, undo } from '@codemirror/commands'
import type { ChangeSpec } from '@codemirror/state'
import { EditorSelection } from '@codemirror/state'
import type { EditorView } from '@codemirror/view'

export type MarkdownFormatAction =
  | 'undo'
  | 'redo'
  | 'h1'
  | 'h2'
  | 'h3'
  | 'bold'
  | 'italic'
  | 'strike'
  | 'code'
  | 'ul'
  | 'ol'
  | 'task'
  | 'quote'
  | 'codeblock'
  | 'hr'
  | 'link'
  | 'wikilink'
  | 'table'

function toggleInlineWrap(view: EditorView, marker: string, placeholder: string): boolean {
  const { state } = view
  const { from, to, empty } = state.selection.main
  const len = marker.length

  if (!empty) {
    const selected = state.sliceDoc(from, to)
    // Case 1: markers sit directly outside the selection.
    if (
      from >= len
      && to + len <= state.doc.length
      && state.sliceDoc(from - len, from) === marker
      && state.sliceDoc(to, to + len) === marker
    ) {
      view.dispatch({
        changes: [
          { from: from - len, to: from, insert: '' },
          { from: to, to: to + len, insert: '' },
        ],
        selection: EditorSelection.range(from - len, to - len),
        scrollIntoView: true,
      })
      view.focus()
      return true
    }
    // Case 2: markers sit inside the selection.
    if (selected.length >= len * 2 && selected.startsWith(marker) && selected.endsWith(marker)) {
      const inner = selected.slice(len, selected.length - len)
      view.dispatch({
        changes: { from, to, insert: inner },
        selection: EditorSelection.range(from, from + inner.length),
        scrollIntoView: true,
      })
      view.focus()
      return true
    }
    // Wrap selected text.
    view.dispatch({
      changes: { from, to, insert: `${marker}${selected}${marker}` },
      selection: EditorSelection.range(from + len, to + len),
      scrollIntoView: true,
    })
    view.focus()
    return true
  }

  // Empty selection: insert placeholder with inner text selected.
  const insert = `${marker}${placeholder}${marker}`
  view.dispatch({
    changes: { from, to, insert },
    selection: EditorSelection.range(from + len, from + len + placeholder.length),
    scrollIntoView: true,
  })
  view.focus()
  return true
}

function toggleHeading(view: EditorView, level: 1 | 2 | 3): boolean {
  const { state } = view
  const { from, to } = state.selection.main
  const startLine = state.doc.lineAt(from).number
  const endLine = state.doc.lineAt(Math.max(from, to > from ? to - 1 : to)).number
  const prefix = `${'#'.repeat(level)} `
  const changes: ChangeSpec[] = []

  for (let n = startLine; n <= endLine; n++) {
    const line = state.doc.line(n)
    const match = line.text.match(/^(\s*)(#{1,6}\s+)?(.*)$/)
    const indent = match?.[1] ?? ''
    const existing = match?.[2] ?? ''
    if (existing === prefix) {
      changes.push({
        from: line.from + indent.length,
        to: line.from + indent.length + existing.length,
        insert: '',
      })
    } else {
      changes.push({
        from: line.from + indent.length,
        to: line.from + indent.length + existing.length,
        insert: prefix,
      })
    }
  }

  view.dispatch({ changes, scrollIntoView: true })
  view.focus()
  return true
}

function toggleLinePrefix(view: EditorView, kind: 'ul' | 'ol' | 'task' | 'quote'): boolean {
  const { state } = view
  const { from, to } = state.selection.main
  const startLine = state.doc.lineAt(from).number
  const endLine = state.doc.lineAt(Math.max(from, to > from ? to - 1 : to)).number
  const lines = []
  for (let n = startLine; n <= endLine; n++) {
    lines.push(state.doc.line(n))
  }

  const patternMap: Record<typeof kind, RegExp> = {
    ul: /^(\s*)[-*+]\s+(?!\[[ xX]\])/,
    ol: /^(\s*)\d+\.\s+/,
    task: /^(\s*)[-*+]\s+\[[ xX]\]\s+/,
    quote: /^(\s*)>\s?/,
  }
  const activePattern = patternMap[kind]
  const nonEmptyLines = lines.filter((l) => l.text.trim().length > 0)
  const allMatched = nonEmptyLines.length > 0 && nonEmptyLines.every((l) => activePattern.test(l.text))

  const changes: ChangeSpec[] = []
  let orderIdx = 1
  for (const line of lines) {
    if (lines.length > 1 && line.text.trim().length === 0) continue

    if (allMatched) {
      const m = line.text.match(activePattern)
      if (m) {
        changes.push({ from: line.from + m[1].length, to: line.from + m[0].length, insert: '' })
      }
      continue
    }

    const indent = line.text.match(/^(\s*)/)?.[1] ?? ''
    const rest = line.text.slice(indent.length)
    // Strip conflicting list/quote markers when switching between block types (keep quote nestable only if needed).
    const existingList = rest.match(/^(?:[-*+]\s+\[[ xX]\]\s+|[-*+]\s+|\d+\.\s+|>\s?)/)
    const replaceLen = kind === 'quote'
      ? (rest.match(/^>\s?/)?.[0].length ?? 0)
      : (existingList?.[0].length ?? 0)
    const nextPrefix =
      kind === 'ul'
        ? '- '
        : kind === 'ol'
          ? `${orderIdx++}. `
          : kind === 'task'
            ? '- [ ] '
            : '> '

    changes.push({
      from: line.from + indent.length,
      to: line.from + indent.length + replaceLen,
      insert: nextPrefix,
    })
  }

  if (changes.length > 0) {
    view.dispatch({ changes, scrollIntoView: true })
  }
  view.focus()
  return true
}

function insertCodeBlock(view: EditorView): boolean {
  const { state } = view
  const { from, to, empty } = state.selection.main
  const line = state.doc.lineAt(from)
  const lead = from > line.from ? '\n' : ''
  if (!empty) {
    const selected = state.sliceDoc(from, to)
    const insert = `${lead}\`\`\`\n${selected}\n\`\`\`\n`
    const langPos = from + lead.length + 3
    view.dispatch({
      changes: { from, to, insert },
      selection: EditorSelection.cursor(langPos),
      scrollIntoView: true,
    })
  } else {
    const placeholder = '在此输入代码'
    const insert = `${lead}\`\`\`\n${placeholder}\n\`\`\`\n`
    const bodyStart = from + lead.length + 4
    view.dispatch({
      changes: { from, to, insert },
      selection: EditorSelection.range(bodyStart, bodyStart + placeholder.length),
      scrollIntoView: true,
    })
  }
  view.focus()
  return true
}

function insertHorizontalRule(view: EditorView): boolean {
  const { state } = view
  const { from, to } = state.selection.main
  const line = state.doc.lineAt(from)
  const lead = from > line.from ? '\n\n' : ''
  const insert = `${lead}---\n\n`
  view.dispatch({
    changes: { from, to, insert },
    selection: EditorSelection.cursor(from + insert.length),
    scrollIntoView: true,
  })
  view.focus()
  return true
}

function insertLink(view: EditorView): boolean {
  const { state } = view
  const { from, to, empty } = state.selection.main
  if (!empty) {
    const selected = state.sliceDoc(from, to)
    const urlPlaceholder = 'https://'
    const insert = `[${selected}](${urlPlaceholder})`
    const urlStart = from + selected.length + 3
    view.dispatch({
      changes: { from, to, insert },
      selection: EditorSelection.range(urlStart, urlStart + urlPlaceholder.length),
      scrollIntoView: true,
    })
  } else {
    const textPlaceholder = '链接文字'
    const insert = `[${textPlaceholder}](https://)`
    view.dispatch({
      changes: { from, to, insert },
      selection: EditorSelection.range(from + 1, from + 1 + textPlaceholder.length),
      scrollIntoView: true,
    })
  }
  view.focus()
  return true
}

function insertWikilink(view: EditorView): boolean {
  const { state } = view
  const { from, to, empty } = state.selection.main
  if (!empty) {
    const selected = state.sliceDoc(from, to)
    const insert = `[[${selected}]]`
    view.dispatch({
      changes: { from, to, insert },
      selection: EditorSelection.cursor(from + insert.length),
      scrollIntoView: true,
    })
    view.focus()
    return true
  }
  view.dispatch({
    changes: { from, to, insert: '[[' },
    selection: EditorSelection.cursor(from + 2),
    scrollIntoView: true,
  })
  view.focus()
  startCompletion(view)
  return true
}

function insertTable(view: EditorView): boolean {
  const { state } = view
  const { from, to } = state.selection.main
  const line = state.doc.lineAt(from)
  const lead = from > line.from ? '\n\n' : ''
  const table = '| 列 1 | 列 2 |\n| --- | --- |\n| 内容 | 内容 |\n'
  const insert = `${lead}${table}`
  const firstCellStart = from + lead.length + 2
  view.dispatch({
    changes: { from, to, insert },
    selection: EditorSelection.range(firstCellStart, firstCellStart + 3),
    scrollIntoView: true,
  })
  view.focus()
  return true
}

export function runMarkdownFormat(view: EditorView, action: MarkdownFormatAction): boolean {
  if (view.state.readOnly) return false
  switch (action) {
    case 'undo':
      view.focus()
      return undo(view)
    case 'redo':
      view.focus()
      return redo(view)
    case 'h1':
      return toggleHeading(view, 1)
    case 'h2':
      return toggleHeading(view, 2)
    case 'h3':
      return toggleHeading(view, 3)
    case 'bold':
      return toggleInlineWrap(view, '**', '加粗文字')
    case 'italic':
      return toggleInlineWrap(view, '*', '斜体文字')
    case 'strike':
      return toggleInlineWrap(view, '~~', '删除文字')
    case 'code':
      return toggleInlineWrap(view, '`', '代码')
    case 'ul':
    case 'ol':
    case 'task':
    case 'quote':
      return toggleLinePrefix(view, action)
    case 'codeblock':
      return insertCodeBlock(view)
    case 'hr':
      return insertHorizontalRule(view)
    case 'link':
      return insertLink(view)
    case 'wikilink':
      return insertWikilink(view)
    case 'table':
      return insertTable(view)
  }
}
