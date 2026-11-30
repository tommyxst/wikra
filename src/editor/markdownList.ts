import { syntaxTree } from '@codemirror/language'
import {
  Annotation,
  EditorSelection,
  StateField,
  type ChangeSpec,
  type EditorState,
  type Extension,
  type StateCommand,
} from '@codemirror/state'

const autoContinueAnnotation = Annotation.define<number | null>()

/**
 * Tracks the 1-based line number of an empty Markdown list/quote line that was
 * automatically created by pressing Enter. Consecutive Enter on that same line
 * dedents or exits the list instead of chaining blank bullets.
 */
const autoContinueField = StateField.define<number | null>({
  create: () => null,
  update(value, tr) {
    const ann = tr.annotation(autoContinueAnnotation)
    if (ann !== undefined) return ann
    if (value === null) return null
    if (tr.docChanged) return null
    const line = tr.newSelection.main.head
    const currentLine = tr.state.doc.lineAt(line).number
    return currentLine === value ? value : null
  },
})

export const markdownListExtension: Extension = autoContinueField

type ParsedPrefix =
  | {
      kind: 'task'
      indent: string
      bullet: string
      delimiter: ''
      checked: boolean
      /** End of full prefix including whitespace before content (relative to line.from). */
      prefixEnd: number
      /** End of mandatory syntax token (e.g. `- [ ]` before trailing space). */
      markerEnd: number
      hasTrailingSpace: boolean
      content: string
    }
  | {
      kind: 'bullet'
      indent: string
      bullet: string
      delimiter: ''
      prefixEnd: number
      markerEnd: number
      hasTrailingSpace: boolean
      content: string
    }
  | {
      kind: 'ordered'
      indent: string
      number: number
      delimiter: '.' | ')'
      prefixEnd: number
      markerEnd: number
      hasTrailingSpace: boolean
      content: string
    }
  | {
      kind: 'quote'
      indent: string
      quotePrefix: string
      prefixEnd: number
      markerEnd: number
      hasTrailingSpace: boolean
      content: string
    }

const IGNORED_TREE_NODES = new Set(['FencedCode', 'CodeBlock', 'HTMLBlock', 'Frontmatter'])

function isInFrontmatter(state: EditorState, pos: number): boolean {
  const { doc } = state
  if (doc.lines < 2) return false
  const firstText = doc.line(1).text.replace(/^\uFEFF/, '')
  if (firstText.trim() !== '---') return false

  let closingLine = -1
  const maxScan = Math.min(doc.lines, 120)
  for (let i = 2; i <= maxScan; i += 1) {
    if (doc.line(i).text.trim() === '---') {
      closingLine = i
      break
    }
  }
  return closingLine >= 2 && pos <= doc.line(closingLine).to
}

function isInIgnoredSyntax(state: EditorState, pos: number): boolean {
  if (isInFrontmatter(state, pos)) return true
  const tree = syntaxTree(state)
  let node: ReturnType<typeof tree.resolveInner> | null = tree.resolveInner(pos, -1)
  while (node) {
    if (IGNORED_TREE_NODES.has(node.name)) return true
    node = node.parent
  }
  return false
}

function columnWidth(indent: string): number {
  let width = 0
  for (let i = 0; i < indent.length; i += 1) {
    width += indent[i] === '\t' ? 4 : 1
  }
  return width
}

function isThematicBreakText(lineText: string): boolean {
  const trimmed = lineText.trim()
  if (trimmed.length < 3) return false
  const first = trimmed[0]
  if (first !== '-' && first !== '*' && first !== '_') return false
  let count = 0
  for (let i = 0; i < trimmed.length; i += 1) {
    const ch = trimmed[i]
    if (ch === first) count += 1
    else if (ch !== ' ' && ch !== '\t') return false
  }
  return count >= 3
}

function parseLinePrefix(lineText: string): ParsedPrefix | null {
  if (isThematicBreakText(lineText)) return null

  // 1. Task list (`- [ ] `, `- [x]`, `* [ ] foo`, etc.)
  const taskMatch = /^([ \t]*)([-+*])[ \t]+(\[[ xX]\])([ \t]+)?(.*)$/.exec(lineText)
  if (taskMatch) {
    const indent = taskMatch[1]
    const bullet = taskMatch[2]
    const box = taskMatch[3]
    const after = taskMatch[4] ?? ''
    const content = taskMatch[5] ?? ''
    if (after.length > 0 || content.length === 0) {
      const markerEnd = lineText.indexOf(box) + box.length
      return {
        kind: 'task',
        indent,
        bullet,
        delimiter: '',
        checked: box[1] !== ' ',
        markerEnd,
        prefixEnd: markerEnd + after.length,
        hasTrailingSpace: after.length > 0,
        content,
      }
    }
  }

  // 2. Empty or non-empty bullet list (`-`, `- `, `- foo`, `* foo`, `+ foo`)
  const bulletEmpty = /^([ \t]*)([-+*])([ \t]*)$/.exec(lineText)
  if (bulletEmpty) {
    const indent = bulletEmpty[1]
    const bullet = bulletEmpty[2]
    const after = bulletEmpty[3]
    const markerEnd = indent.length + bullet.length
    return {
      kind: 'bullet',
      indent,
      bullet,
      delimiter: '',
      markerEnd,
      prefixEnd: markerEnd + after.length,
      hasTrailingSpace: after.length > 0,
      content: '',
    }
  }

  const bulletFull = /^([ \t]*)([-+*])([ \t]+)(.+)$/.exec(lineText)
  if (bulletFull) {
    const indent = bulletFull[1]
    const bullet = bulletFull[2]
    const after = bulletFull[3]
    const content = bulletFull[4]
    const markerEnd = indent.length + bullet.length
    return {
      kind: 'bullet',
      indent,
      bullet,
      delimiter: '',
      markerEnd,
      prefixEnd: markerEnd + after.length,
      hasTrailingSpace: true,
      content,
    }
  }

  // 3. Ordered list (`1.`, `1. `, `1. foo`, `1) foo`)
  const ordEmpty = /^([ \t]*)(\d{1,9})([.)])([ \t]*)$/.exec(lineText)
  if (ordEmpty) {
    const indent = ordEmpty[1]
    const numStr = ordEmpty[2]
    const delimiter = ordEmpty[3] as '.' | ')'
    const after = ordEmpty[4]
    const markerEnd = indent.length + numStr.length + delimiter.length
    return {
      kind: 'ordered',
      indent,
      number: Number.parseInt(numStr, 10),
      delimiter,
      markerEnd,
      prefixEnd: markerEnd + after.length,
      hasTrailingSpace: after.length > 0,
      content: '',
    }
  }

  const ordFull = /^([ \t]*)(\d{1,9})([.)])([ \t]+)(.+)$/.exec(lineText)
  if (ordFull) {
    const indent = ordFull[1]
    const numStr = ordFull[2]
    const delimiter = ordFull[3] as '.' | ')'
    const after = ordFull[4]
    const content = ordFull[5]
    const markerEnd = indent.length + numStr.length + delimiter.length
    return {
      kind: 'ordered',
      indent,
      number: Number.parseInt(numStr, 10),
      delimiter,
      markerEnd,
      prefixEnd: markerEnd + after.length,
      hasTrailingSpace: true,
      content,
    }
  }

  // 4. Blockquote (`>`, `> `, `> text`, `>> text`)
  const quoteMatch = /^([ \t]*)(>(?:[ \t]*>)*)([ \t]*)(.*)$/.exec(lineText)
  if (quoteMatch) {
    const indent = quoteMatch[1]
    const rawMarkers = quoteMatch[2]
    const after = quoteMatch[3]
    const content = quoteMatch[4] ?? ''
    if (after.length > 0 || content.length === 0) {
      const markerEnd = indent.length + rawMarkers.length
      return {
        kind: 'quote',
        indent,
        quotePrefix: `${indent}${rawMarkers}`,
        markerEnd,
        prefixEnd: markerEnd + after.length,
        hasTrailingSpace: after.length > 0,
        content,
      }
    }
  }

  return null
}

function buildNextPrefix(parsed: ParsedPrefix, nextNumber?: number): string {
  switch (parsed.kind) {
    case 'task':
      return `${parsed.indent}${parsed.bullet} [ ] `
    case 'bullet':
      return `${parsed.indent}${parsed.bullet} `
    case 'ordered':
      return `${parsed.indent}${nextNumber ?? parsed.number + 1}${parsed.delimiter} `
    case 'quote':
      return `${parsed.quotePrefix} `
  }
}

function isSameListLevel(a: ParsedPrefix, b: ParsedPrefix): boolean {
  if (columnWidth(a.indent) !== columnWidth(b.indent)) return false
  if (a.kind === 'quote' || b.kind === 'quote') {
    return a.kind === 'quote' && b.kind === 'quote' && a.quotePrefix === b.quotePrefix
  }
  if (a.kind === 'ordered' || b.kind === 'ordered') {
    return a.kind === 'ordered' && b.kind === 'ordered' && a.delimiter === b.delimiter
  }
  return a.bullet === b.bullet
}

function collectOrderedRenumberChanges(
  state: EditorState,
  startLineNumber: number,
  targetIndentWidth: number,
  targetDelimiter: '.' | ')',
  expectedStartNumber: number,
): ChangeSpec[] {
  const { doc } = state
  const changes: ChangeSpec[] = []
  let expected = expectedStartNumber

  for (let ln = startLineNumber; ln <= doc.lines; ln += 1) {
    const line = doc.line(ln)
    if (!line.text.trim()) break
    const parsed = parseLinePrefix(line.text)
    if (!parsed) break
    const w = columnWidth(parsed.indent)
    if (w < targetIndentWidth) break
    if (w > targetIndentWidth) continue
    if (parsed.kind !== 'ordered' || parsed.delimiter !== targetDelimiter) break

    if (parsed.number !== expected) {
      const from = line.from + parsed.indent.length
      const to = from + String(parsed.number).length
      changes.push({ from, to, insert: String(expected) })
    }
    expected += 1
  }

  return changes
}

function findParentOrderedItem(
  state: EditorState,
  fromLineNumber: number,
  targetIndentWidth: number,
): { number: number; delimiter: '.' | ')'; indent: string } | null {
  const { doc } = state
  for (let ln = fromLineNumber - 1; ln >= 1; ln -= 1) {
    const line = doc.line(ln)
    if (!line.text.trim()) return null
    const parsed = parseLinePrefix(line.text)
    if (!parsed) return null
    const w = columnWidth(parsed.indent)
    if (w > targetIndentWidth) continue
    if (w === targetIndentWidth) {
      return parsed.kind === 'ordered'
        ? { number: parsed.number, delimiter: parsed.delimiter, indent: parsed.indent }
        : null
    }
    // We reached an even shallower indent without finding a sibling at targetIndentWidth
    return null
  }
  return null
}

function findPrecedingListItem(
  state: EditorState,
  lineNumber: number,
  maxIndentWidth: number,
): ParsedPrefix | null {
  const { doc } = state
  for (let ln = lineNumber - 1; ln >= 1; ln -= 1) {
    const line = doc.line(ln)
    if (!line.text.trim()) return null
    const parsed = parseLinePrefix(line.text)
    if (!parsed || parsed.kind === 'quote') return null
    if (columnWidth(parsed.indent) <= maxIndentWidth) return parsed
  }
  return null
}

function dedentStringOnce(indent: string, targetWidth?: number): string {
  if (targetWidth !== undefined) {
    if (targetWidth <= 0) return ''
    return ' '.repeat(targetWidth)
  }
  if (indent.endsWith('\t')) return indent.slice(0, -1)
  if (indent.length >= 2) return indent.slice(0, -2)
  return ''
}

function computeDedentTargetIndent(
  state: EditorState,
  lineNumber: number,
  parsed: Exclude<ParsedPrefix, { kind: 'quote' }>,
): { indent: string; outerSibling: ParsedPrefix | null } {
  const curWidth = columnWidth(parsed.indent)
  const { doc } = state
  for (let ln = lineNumber - 1; ln >= 1; ln -= 1) {
    const line = doc.line(ln)
    if (!line.text.trim()) break
    const prev = parseLinePrefix(line.text)
    if (!prev || prev.kind === 'quote') break
    if (columnWidth(prev.indent) < curWidth) {
      return { indent: prev.indent, outerSibling: prev }
    }
  }
  return { indent: dedentStringOnce(parsed.indent), outerSibling: null }
}

/**
 * Obsidian / Typora-style Enter handler:
 * - On an empty starter (`-`, `- `, `1.`, `1. `, `- [ ]`, `>`) freshly typed by the user,
 *   normalizes the starter line (`1. `) and inserts a continued line (`2. `) right below.
 * - On a non-empty list/quote item, splits at the cursor and continues on the next line.
 * - On an auto-continued empty line (or trailing empty item after an existing list item),
 *   dedents one level if indented, or clears the marker to exit the list cleanly.
 */
export const continueMarkdownListOnEnter: StateCommand = ({ state, dispatch }) => {
  const sel = state.selection.main
  if (!sel.empty) return false

  const pos = sel.head
  if (isInIgnoredSyntax(state, pos)) return false

  const line = state.doc.lineAt(pos)
  const parsed = parseLinePrefix(line.text)
  if (!parsed) return false

  const col = pos - line.from
  if (col < parsed.markerEnd) return false

  const autoLine = state.field(autoContinueField, false) ?? null
  const isEmptyItem = parsed.content.trim().length === 0

  if (isEmptyItem) {
    const prevParsed = line.number > 1 ? parseLinePrefix(state.doc.line(line.number - 1).text) : null
    const inExistingSameList = prevParsed !== null && isSameListLevel(prevParsed, parsed)
    const shouldExitOrDedent = autoLine === line.number || inExistingSameList

    if (shouldExitOrDedent) {
      // Nested indented list: first Enter dedents to parent level (Typora/Obsidian behavior)
      if (parsed.kind !== 'quote' && columnWidth(parsed.indent) >= 2) {
        const { indent: outerIndent, outerSibling } = computeDedentTargetIndent(
          state,
          line.number,
          parsed,
        )
        const changes: ChangeSpec[] = []
        let replacement = ''
        const outerWidth = columnWidth(outerIndent)

        if (outerSibling?.kind === 'ordered') {
          replacement = `${outerIndent}${outerSibling.number + 1}${outerSibling.delimiter} `
          changes.push({ from: line.from, to: line.to, insert: replacement })
          changes.push(
            ...collectOrderedRenumberChanges(
              state,
              line.number + 1,
              outerWidth,
              outerSibling.delimiter,
              outerSibling.number + 2,
            ),
          )
        } else if (outerSibling?.kind === 'task') {
          replacement = `${outerIndent}${outerSibling.bullet} [ ] `
          changes.push({ from: line.from, to: line.to, insert: replacement })
        } else if (outerSibling?.kind === 'bullet') {
          replacement = `${outerIndent}${outerSibling.bullet} `
          changes.push({ from: line.from, to: line.to, insert: replacement })
        } else if (parsed.kind === 'ordered') {
          const parentOrd = findParentOrderedItem(state, line.number, outerWidth)
          const num = parentOrd ? parentOrd.number + 1 : 1
          replacement = `${outerIndent}${num}${parsed.delimiter} `
          changes.push({ from: line.from, to: line.to, insert: replacement })
          changes.push(
            ...collectOrderedRenumberChanges(
              state,
              line.number + 1,
              outerWidth,
              parsed.delimiter,
              num + 1,
            ),
          )
        } else {
          replacement = buildNextPrefix({ ...parsed, indent: outerIndent })
          changes.push({ from: line.from, to: line.to, insert: replacement })
        }

        if (parsed.kind === 'ordered') {
          changes.push(
            ...collectOrderedRenumberChanges(
              state,
              line.number + 1,
              columnWidth(parsed.indent),
              parsed.delimiter,
              parsed.number,
            ),
          )
        }

        dispatch(
          state.update({
            changes,
            selection: EditorSelection.cursor(line.from + replacement.length),
            annotations: autoContinueAnnotation.of(line.number),
            scrollIntoView: true,
            userEvent: 'input',
          }),
        )
        return true
      }

      // Top-level empty list/quote line: clear marker to exit list completely
      const changes: ChangeSpec[] = [{ from: line.from, to: line.to, insert: '' }]
      if (parsed.kind === 'ordered') {
        changes.push(
          ...collectOrderedRenumberChanges(
            state,
            line.number + 1,
            columnWidth(parsed.indent),
            parsed.delimiter,
            parsed.number,
          ),
        )
      }
      dispatch(
        state.update({
          changes,
          selection: EditorSelection.cursor(line.from),
          annotations: autoContinueAnnotation.of(null),
          scrollIntoView: true,
          userEvent: 'input',
        }),
      )
      return true
    }

    // Fresh empty starter typed by user (e.g. `1.`, `1. `, `-`, `- `, `- [ ]`, `>`):
    // normalize current starter with trailing space and insert continued prefix on next line.
    const nextPrefix = buildNextPrefix(parsed, parsed.kind === 'ordered' ? parsed.number + 1 : undefined)
    const changes: ChangeSpec[] = []
    let cursorOffsetDelta = 0
    if (!parsed.hasTrailingSpace) {
      const insertSpaceAt = line.from + parsed.markerEnd
      changes.push({ from: insertSpaceAt, to: insertSpaceAt, insert: ' ' })
      cursorOffsetDelta = 1
    }
    const insertBreakAt = line.to
    changes.push({
      from: insertBreakAt,
      to: insertBreakAt,
      insert: state.lineBreak + nextPrefix,
    })

    if (parsed.kind === 'ordered') {
      changes.push(
        ...collectOrderedRenumberChanges(
          state,
          line.number + 1,
          columnWidth(parsed.indent),
          parsed.delimiter,
          parsed.number + 2,
        ),
      )
    }

    // CodeMirror internal doc always counts each line break as length 1 (even under CRLF).
    const nextCursorPos = insertBreakAt + cursorOffsetDelta + 1 + nextPrefix.length
    dispatch(
      state.update({
        changes,
        selection: EditorSelection.cursor(nextCursorPos),
        annotations: autoContinueAnnotation.of(line.number + 1),
        scrollIntoView: true,
        userEvent: 'input',
      }),
    )
    return true
  }

  // Non-empty item: continue on next line, splitting text at cursor if inside body
  const splitFrom = Math.max(pos, line.from + parsed.prefixEnd)
  let trimFrom = splitFrom
  while (trimFrom > line.from + parsed.prefixEnd && /[ \t]/.test(line.text[trimFrom - line.from - 1])) {
    trimFrom -= 1
  }
  const tailText = line.text.slice(splitFrom - line.from).replace(/^[ \t]+/, '')
  const nextPrefix = buildNextPrefix(parsed, parsed.kind === 'ordered' ? parsed.number + 1 : undefined)
  const changes: ChangeSpec[] = [
    {
      from: trimFrom,
      to: line.to,
      insert: state.lineBreak + nextPrefix + tailText,
    },
  ]

  if (parsed.kind === 'ordered') {
    changes.push(
      ...collectOrderedRenumberChanges(
        state,
        line.number + 1,
        columnWidth(parsed.indent),
        parsed.delimiter,
        parsed.number + 2,
      ),
    )
  }

  // Internal doc cursor moves 1 char for the line break + nextPrefix.length
  const nextCursor = trimFrom + 1 + nextPrefix.length
  const nextAutoLine = tailText.length === 0 ? line.number + 1 : null
  dispatch(
    state.update({
      changes,
      selection: EditorSelection.cursor(nextCursor),
      annotations: autoContinueAnnotation.of(nextAutoLine),
      scrollIntoView: true,
      userEvent: 'input',
    }),
  )
  return true
}

/**
 * Deletes the whole Markdown list/quote marker (or dedents one level if indented)
 * when Backspace is pressed immediately after the prefix.
 */
export const backspaceMarkdownList: StateCommand = ({ state, dispatch }) => {
  const sel = state.selection.main
  if (!sel.empty) return false

  const pos = sel.head
  if (isInIgnoredSyntax(state, pos)) return false

  const line = state.doc.lineAt(pos)
  const parsed = parseLinePrefix(line.text)
  if (!parsed) return false

  const col = pos - line.from
  if (col !== parsed.prefixEnd) return false

  if (parsed.kind !== 'quote' && columnWidth(parsed.indent) >= 2) {
    return dedentMarkdownList({ state, dispatch })
  }

  const changes: ChangeSpec[] = [{ from: line.from, to: line.from + parsed.prefixEnd, insert: '' }]
  if (parsed.kind === 'ordered') {
    changes.push(
      ...collectOrderedRenumberChanges(
        state,
        line.number + 1,
        columnWidth(parsed.indent),
        parsed.delimiter,
        parsed.number,
      ),
    )
  }
  dispatch(
    state.update({
      changes,
      selection: EditorSelection.cursor(line.from),
      annotations: autoContinueAnnotation.of(null),
      scrollIntoView: true,
      userEvent: 'delete.backward',
    }),
  )
  return true
}

/**
 * Indents the active list line relative to its preceding sibling (aligning
 * ordered sublist content cleanly and resetting nested ordered numbering to 1).
 */
export const indentMarkdownList: StateCommand = ({ state, dispatch }) => {
  const sel = state.selection.main
  if (!sel.empty) return false

  const pos = sel.head
  if (isInIgnoredSyntax(state, pos)) return false

  const line = state.doc.lineAt(pos)
  const parsed = parseLinePrefix(line.text)
  if (!parsed || parsed.kind === 'quote') return false

  const curWidth = columnWidth(parsed.indent)
  const prev = findPrecedingListItem(state, line.number, curWidth)
  let indentStep = 2
  if (prev && columnWidth(prev.indent) === curWidth) {
    indentStep = Math.max(2, Math.min(4, prev.prefixEnd - prev.indent.length))
  }
  const addedIndent = ' '.repeat(indentStep)
  const newIndent = parsed.indent + addedIndent
  const newIndentWidth = columnWidth(newIndent)

  const changes: ChangeSpec[] = [{ from: line.from, to: line.from, insert: addedIndent }]
  let cursorDelta = addedIndent.length

  if (parsed.kind === 'ordered') {
    const parentOrdered = findParentOrderedItem(state, line.number, newIndentWidth)
    const nestedNum = parentOrdered ? parentOrdered.number + 1 : 1
    if (nestedNum !== parsed.number) {
      const numFrom = line.from + parsed.indent.length
      const oldLen = String(parsed.number).length
      const nextStr = String(nestedNum)
      changes.push({ from: numFrom, to: numFrom + oldLen, insert: nextStr })
      if (pos - line.from >= parsed.indent.length + oldLen) {
        cursorDelta += nextStr.length - oldLen
      }
    }
    // Renumber outer siblings that came after this item
    changes.push(
      ...collectOrderedRenumberChanges(
        state,
        line.number + 1,
        curWidth,
        parsed.delimiter,
        parsed.number,
      ),
    )
    // Renumber nested ordered siblings directly under the newly indented item
    changes.push(
      ...collectOrderedRenumberChanges(
        state,
        line.number + 1,
        newIndentWidth,
        parsed.delimiter,
        nestedNum + 1,
      ),
    )
  }

  const keepAuto = state.field(autoContinueField, false) === line.number ? line.number : null
  dispatch(
    state.update({
      changes,
      selection: EditorSelection.cursor(pos + cursorDelta),
      annotations: autoContinueAnnotation.of(keepAuto),
      scrollIntoView: true,
      userEvent: 'input',
    }),
  )
  return true
}

/**
 * Dedents an indented list line one level and updates affected ordered list numbers.
 */
export const dedentMarkdownList: StateCommand = ({ state, dispatch }) => {
  const sel = state.selection.main
  if (!sel.empty) return false

  const pos = sel.head
  if (isInIgnoredSyntax(state, pos)) return false

  const line = state.doc.lineAt(pos)
  const parsed = parseLinePrefix(line.text)
  if (!parsed || parsed.kind === 'quote' || parsed.indent.length === 0) return false

  const curWidth = columnWidth(parsed.indent)
  const { indent: nextIndent } = computeDedentTargetIndent(state, line.number, parsed)
  const nextWidth = columnWidth(nextIndent)

  const changes: ChangeSpec[] = [
    { from: line.from, to: line.from + parsed.indent.length, insert: nextIndent },
  ]
  const col = pos - line.from
  let cursorDelta = col >= parsed.indent.length ? nextIndent.length - parsed.indent.length : Math.min(0, nextIndent.length - col)

  if (parsed.kind === 'ordered') {
    const parentOrd = findParentOrderedItem(state, line.number, nextWidth)
    const nextNum = parentOrd ? parentOrd.number + 1 : 1
    if (nextNum !== parsed.number) {
      const numFrom = line.from + parsed.indent.length
      const oldLen = String(parsed.number).length
      const nextStr = String(nextNum)
      changes.push({ from: numFrom, to: numFrom + oldLen, insert: nextStr })
      if (col >= parsed.indent.length + oldLen) {
        cursorDelta += nextStr.length - oldLen
      }
    }
    changes.push(
      ...collectOrderedRenumberChanges(
        state,
        line.number + 1,
        curWidth,
        parsed.delimiter,
        parsed.number,
      ),
    )
    changes.push(
      ...collectOrderedRenumberChanges(
        state,
        line.number + 1,
        nextWidth,
        parsed.delimiter,
        nextNum + 1,
      ),
    )
  }

  const keepAuto = state.field(autoContinueField, false) === line.number ? line.number : null
  dispatch(
    state.update({
      changes,
      selection: EditorSelection.cursor(Math.max(line.from, pos + cursorDelta)),
      annotations: autoContinueAnnotation.of(keepAuto),
      scrollIntoView: true,
      userEvent: 'input',
    }),
  )
  return true
}
